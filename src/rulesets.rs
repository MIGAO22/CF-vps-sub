use crate::fetch::Fetcher;
use futures_util::StreamExt;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// 规则集是公开静态文件，抓一次可以复用很久；抓失败就降级，不拖垮整份订阅。
const CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);

/// 单次响应里内联规则的总量上限，超过就截断而不是把配置撑爆。
pub const MAX_INLINE_RULES: usize = 30_000;
const MAX_RULES_PER_SET: usize = 20_000;

/// 内联时保留的规则类型。URL-REGEX 与 SCRIPT 在新内核里已告警或废弃，
/// 经典内核更是直接报错，所以旧格式一律丢弃。
const SUPPORTED: &[&str] = &[
    "DOMAIN",
    "DOMAIN-SUFFIX",
    "DOMAIN-KEYWORD",
    "DOMAIN-REGEX",
    "GEODATASITE",
    "GEOSITE",
    "GEOIP",
    "IP-CIDR",
    "IP-CIDR6",
    "IP-SUFFIX",
    "PROCESS",
    "PROCESS-PATH",
    "SRC-IP-CIDR",
    "SRC-IP-CIDR6",
    "USER-AGENT",
];

#[derive(Clone, Debug)]
struct ParsedRule {
    kind: String,
    value: String,
    tail: Vec<String>,
}

#[derive(Clone)]
struct Cached {
    at: Instant,
    rules: Arc<Vec<ParsedRule>>,
}

#[derive(Clone)]
pub struct RuleSets {
    fetcher: Fetcher,
    cache: Arc<Mutex<HashMap<String, Cached>>>,
}

fn parse_rules(text: &str) -> Vec<ParsedRule> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let mut parts = line.split(',');
        let kind = match parts.next() {
            Some(kind) => kind.trim().to_ascii_uppercase(),
            None => continue,
        };
        if !SUPPORTED.contains(&kind.as_str()) {
            continue;
        }
        let value = match parts.next() {
            Some(value) => value.trim().to_string(),
            None => continue,
        };
        if value.is_empty() {
            continue;
        }
        // 第三段是规则集自带的策略名，渲染时按模板分组改写，这里只留 no-resolve 之类的尾参
        let tail: Vec<String> = parts
            .skip(1)
            .map(|part| part.trim().to_string())
            .filter(|part| !part.is_empty())
            .collect();
        out.push(ParsedRule { kind, value, tail });
        if out.len() >= MAX_RULES_PER_SET {
            break;
        }
    }
    out
}

impl RuleSets {
    pub fn new(fetcher: Fetcher) -> Self {
        Self {
            fetcher,
            cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    async fn load(&self, url: &str) -> Arc<Vec<ParsedRule>> {
        {
            let cache = self.cache.lock().await;
            if let Some(entry) = cache.get(url) {
                if entry.at.elapsed() < CACHE_TTL {
                    return entry.rules.clone();
                }
            }
        }
        let rules = match self.fetcher.success_text(url).await {
            Ok(text) => Arc::new(parse_rules(&text)),
            Err(error) => {
                tracing::warn!(%error, url, "规则集抓取失败，该集合的分流条件将被跳过");
                Arc::new(Vec::new())
            }
        };
        self.cache.lock().await.insert(
            url.to_string(),
            Cached {
                at: Instant::now(),
                rules: rules.clone(),
            },
        );
        rules
    }

    /// 按 `wanted` 的顺序返回每个 (规则集下标, 目标分组) 展开出的规则行，
    /// 调用方据此把规则插回模板里原来的位置。重复行只保留第一次出现。
    pub async fn inline(&self, wanted: &[(usize, String)]) -> Vec<Vec<String>> {
        let mut urls: HashMap<usize, String> = HashMap::new();
        for (index, _) in wanted {
            if let Some(url) = crate::templates::rule_url(*index) {
                urls.entry(*index).or_insert_with(|| url.to_string());
            }
        }
        // 一次模板可能引用几十个规则集，串行抓取会把首包拖到十几秒，这里限并发预取
        let pending = futures_util::stream::iter(urls)
            .map(|(index, url)| async move { (index, self.load(&url).await) })
            .buffer_unordered(8)
            .collect::<HashMap<usize, Arc<Vec<ParsedRule>>>>();
        let loaded = pending.await;

        let mut seen: HashSet<String> = HashSet::new();
        let mut groups: Vec<Vec<String>> = Vec::with_capacity(wanted.len());
        for (index, group) in wanted {
            let mut lines = Vec::new();
            if let Some(rules) = loaded.get(index) {
                for rule in rules.iter() {
                    let mut line = format!("{},{},{}", rule.kind, rule.value, group);
                    for extra in &rule.tail {
                        line.push(',');
                        line.push_str(extra);
                    }
                    if seen.insert(line.clone()) {
                        lines.push(line);
                    }
                }
            }
            groups.push(lines);
        }
        groups
    }
}

/// 给调用方一个显式的总量上限，避免一次请求把配置撑爆。
pub fn cap_rules(groups: Vec<Vec<String>>, max: usize) -> (Vec<Vec<String>>, usize) {
    let mut budget = max;
    let mut kept = Vec::with_capacity(groups.len());
    let mut dropped = 0usize;
    for lines in groups {
        if budget == 0 {
            dropped += lines.len();
            kept.push(Vec::new());
            continue;
        }
        if lines.len() <= budget {
            budget -= lines.len();
            kept.push(lines);
        } else {
            let (head, tail) = lines.split_at(budget);
            dropped += tail.len();
            budget = 0;
            kept.push(head.to_vec());
        }
    }
    if dropped > 0 {
        tracing::warn!(dropped, "内联规则集超过上限，已截断");
    }
    (kept, dropped)
}
