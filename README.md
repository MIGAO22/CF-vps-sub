# CF-vps订阅

由 Cloudflare Worker 单文件脚本重构而来的 Rust 订阅生成服务，面向 VPS 常驻运行。保留优选域名、多 IP 源、VLESS/Trojan/VMess、WebSocket/XHTTP/gRPC、ECH、Base64/Clash/Surge/Quantumult X 输出和配置台，并加入缓存、限流、安全响应头与公网抓取校验。

## 功能

- 一个 Axum 服务同时提供配置台、订阅接口、健康检查和受保护的调试接口。
- 配置台主页保留全部订阅功能；设置页集中版本检查/更新指引、登录密码、服务配置与安全状态。
- 优选 IP 来源共 22 个，可多选；按钮按宽度自动换行，不会挤在一行。
- 已移除 VPS 无用的“原生地址”节点及前端开关。
- 远程 IP 源：GitHub 优选列表、VPS789 三网榜、VPS789 综合榜、BestProxy 反代池、Uouin 动态接口。
- VPS789 使用单飞刷新与可配置的成功缓存；上游失败时回退内存旧数据。
- 同一订阅 URL 生成确定性结果；多源并发抓取，但按固定来源顺序输出。
- 管理页支持密码登录、HMAC 签名会话、CSRF、登录限流和安全 Cookie。
- 自定义列表仅允许 HTTP(S) 公网地址，逐跳校验重定向，拒绝私网、链路本地和云元数据地址。
- 响应体、来源条目和最终节点数量均可限制；旧版多 URL 文本最多抓取 4 个地址。
- 全站并发上限为 16，超载时返回 503。

## 优选 IP 来源

保留原有 5 个来源，并新增以下 15 个公共来源。所有新增来源均按纯 IP 列表解析，自动跳过元数据、域名和重复项；第三方地址可能随时变更或下线，单个来源失败不会影响其他来源。

| Key | 来源 | 地址 |
| --- | --- | --- |
| `wetest` | WeTest | [wetest/ipv4.txt](https://bestcf.tools12345.com/wetest/ipv4.txt) |
| `uouin` | Uouin 聚合 | [uouin/all.txt](https://bestcf.tools12345.com/uouin/all.txt) |
| `xinyitang3` | Mia | [xinyitang3/ipv4.txt](https://bestcf.tools12345.com/xinyitang3/ipv4.txt) |
| `tiancheng` | 天诚 | [tiancheng/all.txt](https://bestcf.tools12345.com/tiancheng/all.txt) |
| `s5gy` | S5 公益 | [s5gy/all.txt](https://bestcf.tools12345.com/s5gy/all.txt) |
| `gslege` | Gslege | [gslege/Cfxyz.txt](https://bestcf.tools12345.com/gslege/Cfxyz.txt) |
| `junzhen` | JZ | [best_ips.txt](https://cf.junzhen.qzz.io/best_ips.txt) |
| `svip` | SVIP | [best_ips.txt](https://raw.githubusercontent.com/svip-s/cloudflare_ip/refs/heads/main/best_ips.txt) |
| `loveztm` | Love-ZTM | [best_ips.txt](https://raw.githubusercontent.com/love-ztm/cfip/refs/heads/main/best_ips.txt) |
| `ymyuuu` | IPDB | [bestcfv4.txt](https://raw.githubusercontent.com/ymyuuu/IPDB/refs/heads/main/BestCF/bestcfv4.txt) |
| `yuanxiawan` | CF IPv4 DB | [cfip.txt](https://raw.githubusercontent.com/yuanxiawan/cfipv4db/refs/heads/main/cfip.txt) |
| `cmliu` | CM | [cmliu/all.txt](https://bestcf.tools12345.com/cmliu/all.txt) |
| `joname1` | Joname | [ipv4.txt](https://raw.githubusercontent.com/joname1/BestCFip/refs/heads/main/ipv4.txt) |
| `jiechaocc` | JieChao | [ipapi.txt](https://raw.githubusercontent.com/JieChaoCC/cf-ip-auto/refs/heads/main/data/ipapi.txt) |
| `ahang39` | Ahang | [all.txt](https://raw.githubusercontent.com/ahang39/router/refs/heads/main/all.txt) |
| `market` | AxisNow 提供商 | 边缘市场里选中的提供商调度域，见「边缘市场提供商」，存于 `market.json`；页面上由「启用 AxisNow 边缘市场」开关控制，不在 IP 来源按钮里 |
| `axisnow` | AxisNow 三网调度域 | 见下方「AxisNow 三网调度域」，取自 `CF_SUB_AXISNOW_HOSTS`，不抓取远程列表 |

默认只启用 `vvhan,hostmonit,bestproxy`。`dynamic` 依赖 Uouin 开放接口密钥，未配置 `CF_SUB_DYNAMIC_TOKEN`/`CF_SUB_DYNAMIC_SECRET` 时必定失败，因此不再默认勾选。多源抓取最多并发 8 个，结果按来源目录顺序输出。

## 快速部署

### 一键部署（推荐）

适用于使用 systemd 的 Linux VPS，自动识别 x86_64/aarch64，下载 Release、校验 SHA256、生成管理密码和会话密钥，并安装启动服务。默认对外端口为 `6699`：

```bash
curl -fsSL https://raw.githubusercontent.com/MIGAO22/CF-vps-sub/main/deploy.sh -o /tmp/cf-vps-sub-deploy.sh && sudo sh /tmp/cf-vps-sub-deploy.sh
```

自定义端口、密码或版本：

```bash
curl -fsSL https://raw.githubusercontent.com/MIGAO22/CF-vps-sub/main/deploy.sh -o /tmp/cf-vps-sub-deploy.sh && sudo sh /tmp/cf-vps-sub-deploy.sh --port 8888 --password 'your-strong-password' --version v0.2.0
```

也可以先下载脚本再执行：

```bash
curl -fsSL https://raw.githubusercontent.com/MIGAO22/CF-vps-sub/main/deploy.sh -o deploy.sh
sudo sh deploy.sh --port 6699
```

部署完成后会打印访问地址和随机管理密码，配置保存在 `/etc/cf-vps-sub.env`。重复运行会保留已有密码和会话密钥；使用 `--port` 可修改端口。交互式 SSH 安装完成后会自动进入管理菜单，非交互安装或更新时可加 `--no-menu`。脚本不会自动修改防火墙，请按需放行 TCP 端口：

```bash
sudo ufw allow 6699/tcp
# 或 firewalld: sudo firewall-cmd --permanent --add-port=6699/tcp && sudo firewall-cmd --reload
```

### SSH 管理菜单

随时运行：

```bash
sudo cf-vps-sub-manage
# 或使用 c 快捷入口
sudo c
```

菜单提供：启动、停止、重启、查看日志、GitHub 项目、放行端口、改端口、改登录密码、改访问路径、编辑优选 IP/域名来源、自定义订阅转换地址、更新、卸载，以及域名/公网 IP 的 Caddy 自动 HTTPS 申请与续期。在 SSH 终端输入 `c` 可随时唤出菜单列表；菜单内按 `c` 也会重新唤出列表，按 `0` 退出。

访问路径是可选 URL 前缀，例如设置为 `/cf` 后，配置台为 `/cf/`，订阅为 `/cf/{UUID}/sub`。SSL 选项会安装/配置 Caddy 并放行 80、443：域名可申请公共受信证书并自动续期；公网 IP 默认使用 Caddy 本地 CA 自签名证书，需客户端手动信任。域名需提前解析到本机，80/443 需未被占用。

### 网页设置页

设置页提供：

- **订阅混淆**（第一项，默认开启）：**只在链接要交给第三方转换后端时生效**——把 `domain`、`path`、`ipSources` 收拢成 `/sub?s=<base64url>`，不让它们以可读形式留在对方的访问日志里。直连本服务的链接始终保持明文，便于阅读和手工修改。服务端两种形式都接受，已发出去的 `s=` 链接不受影响。
  注意这是**编码不是加密**——一次 base64 解码即可还原，它不构成对转换器运营者或抓包者的防护。要真正不让第三方拿到内容，用下一条的「第三方订阅转换」开关；要防抓包，得给服务套 TLS。
- **第三方订阅转换**（默认关闭）：所有客户端链接只指向本服务，由 VPS 输出对应格式，第三方转换器拿不到 UUID，也拿不到节点列表。只有打开本项才会按「自定义订阅转换地址」拼转换链接；关闭状态下若某客户端暂无原生格式，页面会直接说明，不会偷偷把链接送回第三方。
- 当前版本、最新 Release 检查和更新指引；实际更新仍通过 `sudo c` 的 12 号选项执行，网页不会直接修改系统文件。
- 登录密码修改；保存后会话密钥会轮换，旧会话立即失效，新密码保存在 `/var/lib/cf-vps-sub/credentials.json`，重启后继续生效。
- 服务端口、访问路径、默认 IP/域名来源、转换地址、SSL、安全 Cookie 与订阅鉴权状态；这些配置通过 `sudo c` 对应选项修改。

如手动编辑 `/etc/cf-vps-sub.env` 中的密码，请先删除凭据文件，或使用网页/SSH 菜单改密，否则启动时会优先读取已保存的凭据。

### 二进制 + systemd

下载与本机架构匹配的 Release 压缩包并校验 `SHA256SUMS`，然后：

```bash
tar -xzf cf-vps-sub-x86_64-unknown-linux-gnu.tar.gz
cd cf-vps-sub-x86_64-unknown-linux-gnu
sudo cp .env.example /etc/cf-vps-sub.env
sudo chmod 600 /etc/cf-vps-sub.env
sudo editor /etc/cf-vps-sub.env
# 至少设置 CF_SUB_PASSWORD；建议同时设置 CF_SUB_SESSION_SECRET
sudo sh deploy/install.sh ./cf-vps-sub
sudo systemctl status cf-vps-sub
```

服务默认监听 `0.0.0.0:6699`，可通过 `CF_SUB_PORT` 自定义。生产环境请放在 HTTPS 反向代理之后，并设置 `CF_SUB_COOKIE_SECURE=true`。

Nginx 示例：

```nginx
location / {
    proxy_pass http://127.0.0.1:6699;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
    proxy_set_header X-Forwarded-Proto $scheme;
}
```

只有确认反向代理会覆盖 `X-Forwarded-For` 时，才设置 `CF_SUB_TRUST_PROXY=true`。

### Docker Compose

```bash
cp .env.example .env
# 编辑 .env，设置 CF_SUB_PASSWORD 和 CF_SUB_SESSION_SECRET
docker compose up -d --build
docker compose logs -f
```

Compose 默认将宿主机的 `6699` 映射到容器内的 `3000`，并且只绑定到 `127.0.0.1`。修改 `.env` 中的 `CF_SUB_PORT` 即可自定义宿主机对外端口；直接运行镜像时容器默认监听 `6699`。Compose 使用命名卷保存网页修改后的密码和会话密钥。

## 路由

| 方法 | 路径 | 说明 |
| --- | --- | --- |
| GET | `/` | 配置台；设置密码时先显示登录页 |
| POST | `/mm-login` | 登录，必须同时提交有效 CSRF |
| POST | `/mm-logout` | 退出登录，必须提交有效 CSRF |
| GET | `/{id}/sub` | 生成订阅，`domain` 必填 |
| GET | `/health` | 健康检查 |
| GET | `/api/status` | 缓存和限制状态，需密码登录 |
| POST | `/api/axisnow-token` | 保存或清除 AxisNow API 密钥，需密码登录和 CSRF |
| POST | `/api/axisnow-test` | 测试 AxisNow 连通性，需密码登录和 CSRF |
| POST | `/api/endpoint` | 保存提供商回源用的端点域名与回源域名，需密码登录和 CSRF |
| GET | `/api/endpoint-status` | 读取端点、令牌与证书状态；`?deep=1` 才会去查 AxisNow |
| POST | `/api/endpoint-setup` | 一键补所有权 TXT 并创建端点域，需要 Cloudflare 令牌 |
| POST | `/api/cert-issue` | 检测已有证书，缺记录则补 DCV CNAME 并申请签发 |
| POST | `/api/cf-token` | 保存 Cloudflare API 令牌（同值去重，只回显末 4 位） |
| POST | `/api/cf-token-remove` | 删除一把 Cloudflare API 令牌 |
| GET | `/api/market` | 边缘市场列表（含免费流量额度与 `latency_ms`），需密码登录 |
| POST | `/api/market-subscribe` | 用邀请码订阅某个提供商并记录其调度域，需密码登录和 CSRF |
| POST | `/api/market-remove` | 取消选择某个提供商，需密码登录和 CSRF |
| POST | `/test-optimize-api?url=` | 抓取并解析自定义列表，需密码登录和 CSRF |
| POST | `/test-vps789` | 强制刷新 VPS789，需密码登录和 CSRF |
| POST | `/test-bestproxy` | 逐个探测 BestProxy 端点，需密码登录和 CSRF |

未设置 `CF_SUB_PASSWORD` 时，调试接口返回 404。订阅接口默认公开；设置 `CF_SUB_REQUIRE_AUTH_SUB=true` 后，订阅也要求登录。设置 `CF_SUB_BASE_PATH=/cf` 后，下表所有路径都会加上 `/cf` 前缀。

## 内置订阅模板

首页提供两个互相独立的模板选择器（Clash / Loon），默认「不使用模板」。开启第三方订阅转换时模板不参与——模板是本服务的原生输出能力。

- 目录取自 ACL4SSR 的 33 个 INI（与 subconverter `base/config` 自带的是同一批），选出规则集互不重复、且覆盖负载均衡/故障转移的 20 个变体。
- 服务端不合并节点：Clash 输出单个 `proxy-providers`，各分组用自带 `filter` 挑节点（provider 必须通过 `use:` 引用，写进 `proxies` 会 parse 失败），分流用 `rule-providers` + `RULE-SET`；Loon 对应 `[Remote Proxy]` + `[Remote Filter]` + `[Remote Rule]`。节点归组与规则下载都由客户端完成，订阅体积不增长。
- `load-balance` 显式写 `strategy: round-robin`（mihomo 默认是 `consistent-hashing`，不写就不是轮询）；Loon 侧对应 `algorithm=round-robin`。
- `target=providers` 输出 `{proxies: [...]}` YAML 专供 provider 拉取——mihomo 的 provider 不解析订阅链接列表，只吃 YAML。
- 20 份 Clash 输出与全部远程规则 URL 已在真机用 mihomo v1.19.17 逐份校验通过。Loon 没有命令行校验器，仅做结构核对，且分组名剥离 emoji（官方文档只证实中文名可用）。

## AxisNow 三网调度域（可选）

`ipSources` 里多了一个 `axisnow` 来源。它不抓取任何远程列表，而是把你在 [AxisNow](https://www.axisnow.io/zh) 「DNS 路由」里创建的**调度域**直接当作节点服务器地址：

```bash
CF_SUB_AXISNOW_HOSTS=cf3w.alidns-2.com
CF_SUB_AXISNOW_NAMESERVER=223.5.5.5
```

留空即整个来源关闭，输出与不含该功能的版本逐字节一致。

工作原理是权威 DNS 按查询来源的运营商和省份返回当前最快的若干个地址，坏地址由 AxisNow 的中国大陆拨测点自动剔除。也就是说「哪个 IP 现在对你这一网最快」这件事交给服务端持续拨测，不再依赖社区隔天更新的静态列表。

**必须知道的两件事：**

1. 调度域后缀必须是 `.alidns-N.com`。`.awsdns-N.com` 的线路粒度只到大洲和国家，按电信/联通/移动分不出结果。
2. 分线路判定看的是**递归 DNS 的出口**，不是访客的真实 IP。客户端把解析发去海外 DoH，三网分流失准，所以订阅里务必保留若干 IP 直连节点兜底。

选中 `axisnow` 来源时，Clash（mihomo）输出会追加一段 `dns:`：

```yaml
dns:
  enable: true
  proxy-server-nameserver:
    - 223.5.5.5
  proxy-server-nameserver-policy:
    cf3w.alidns-2.com: 223.5.5.5
```

只写这三个键——`proxy-server-nameserver` 系列是 mihomo 专用于解析节点地址的通道，不碰系统解析；不会写 `enhanced-mode`、`fake-ip`、`nameserver`，以免接管客户端已有的 DNS 设置。用 `axisdns=off` 可在单条订阅链接上关掉这段，节点照常输出。

强制附带只兜底**老链接**。新页面生成的链接会把用户意图写进去，此时以链接为准：

- `ipSources=none` —— 关掉整个 IP 来源组（优选 IP 和自有调度域都不再附带；留空不等于关闭，留空会被当成"没传参数"回落到服务端默认来源）。
- `axisnow=no` —— 单独关掉自有调度域。
- `market=yes` / `market=no` —— 提供商线路的独立开关，对应页面上的「启用 AxisNow 边缘市场」。它**不受 `ipSources` 和强制附带约束**：`market=yes` 即使 `CF_SUB_AXISNOW_FORCE=false` 也会下发，`market=no` 即使开着强制附带也不会下发。

`target=providers` 是给 `proxy-providers` 解析的裸节点列表，多一个顶层键会让整份配置失效，因此不追加 dns 段。Loon 和 sing-box 没有等价的「仅节点解析」开关，同样不追加。

### 让已发出的链接也用上调度域

订阅链接里写死了 `ipSources=...`，服务端改默认值对它们无效。设 `CF_SUB_AXISNOW_FORCE=true` 后，只要配了调度域，**所有**链接（旧链接也一样）自动附带调度域节点和 dns 段，用户不必重新订阅：

```bash
CF_SUB_AXISNOW_HOSTS=cf3w.alidns-3.com
CF_SUB_AXISNOW_FORCE=true
```

默认 `false`，此时只有勾选了该来源的链接才含调度域节点。旧版兼容分支（`ipSources=` 空值）不受此开关影响。

### 设置页的 API 密钥

设置页新增「AxisNow 三网调度」一节，显示当前调度域、强制附带状态，并提供密钥输入框与**测试连接**按钮。密钥存进 `CF_SUB_AXISNOW_STORE`（默认 `/var/lib/cf-vps-sub/axisnow.json`，0600），页面只回显末 4 位，留空保存即删除。

它**不写进** `/etc/cf-vps-sub.env`：那个文件是 systemd 的 `EnvironmentFile`，写进去会让订阅服务的进程环境凭空多持有一份密钥。测试连接走 `api_tokens_verifications`，返回只含令牌名称与状态，不含密钥本身。

> Cloudflare 对 `api.axisnow.io` 的非浏览器 User-Agent 会下发 JS 人机验证，裸 `curl` 拿到的是 403 挑战页而不是 JSON。本服务发起的请求一律带浏览器 UA，自己排查时也要加。

### 边缘市场提供商

主页「优选 IP 来源」下方新增 **AxisNow 边缘市场** 区块，列出平台上全部公开提供商，按钮上依次标注**免费流量额度**和**延迟**（如 `cloudbays · 不限流量 · 201ms`），悬停可看说明、订阅人数和调度域。点一下即订阅（用设置页保存的 API 令牌调 `tenant_subscriptions`），再点一下取消选择；结果存在 `/var/lib/cf-vps-sub/market.json`。

延迟是**服务器到该提供商边缘的 ICMP ping 平均 RTT**，每 10 分钟重测一次，`/api/market` 里叫 `latency_ms`。三点限制要清楚：它不是用户本地到边缘的延迟；不含边缘回源到你服务器那一段；AxisNow 自己的大陆拨测接口（`public/market-listings/{uuid}/domains/{domain}/probe-status`）目前所有条目 `avg_connect_latency` 都返回 0，所以只能服务端测。测不到的显示 `测速中`，页面会在 5 秒后自动补一次轮询；**已经测过但失败**的显示 `不可测`（`latency_known` 为真），不会无限轮询。

ping 需要**非特权 ICMP 套接字**：服务在 `CapabilityBoundingSet=` 为空的沙箱里跑，拿不到 `CAP_NET_RAW`，所以只能走 `SOCK_DGRAM/IPPROTO_ICMP`。部分主机（尤其 VPS 供应商的加固镜像）把 `net.ipv4.ping_group_range` 设成 `1 0`，等于禁用它，iputils 会退回 SOCK_RAW 然后被沙箱拒绝。这时加一条 sysctl 即可，不必放松服务的能力集：

```bash
printf 'net.ipv4.ping_group_range = 0 2147483647\n' | sudo tee /etc/sysctl.d/99-cf-vps-sub-ping.conf
sudo sysctl --system
```

不配也不会影响其他功能，只是市场列表的延迟列一直显示 `不可测`。ping 走系统 `ping -c 3 -W 2`，主机名先经 `safe_host` 白名单校验（只允许字母数字点横杠、不得以 `-` 开头），不合法就不 spawn 命令。

被选中的提供商会作为节点输出，并**单独汇总成一个 `AxisNow提供商` select 分组**，只含这些线路；顶层 `PROXY` 引用该分组而不是逐个列节点，所以在客户端里可以整组切换。节点名以 `AxisNow-` 开头，与自己的调度域（`三网优选`）互不混淆。

生成范围：**Clash（mihomo）、Loon、sing-box** 三种输出都带该分组。Surge 和 Quantumult X 的分组语法不同，暂不生成（节点仍在列表里，只是没有独立分组）。**使用内置模板时不追加该分组**——模板的分组来自 ACL4SSR 的 INI，硬插一个空引用会让客户端整份配置失效。

订阅动作要求令牌角色是**超级管理员**；用较小的角色会得到 AxisNow 的 `11009`，界面会直接提示去控制台改角色。市场列表本身免鉴权，任何人都能读。

**提供商节点必须配 `CF_SUB_AXISNOW_SNI`，否则连不通。** AxisNow 边缘是按域名选路的七层反向代理：它只在 SNI 命中你租户里注册并验证过的「域」时才回源，收到源站域名会直接 TLS alert 拒绝。所以要在 AxisNow 控制台「端点 › 域」新建一个端点域名（例如 `cfaxn.你的域.com`，**不要**把它绑到 Worker/Pages 上），回源配置填：源地址 = 你的源站域名、回源协议 https、回源 Host = 源站域名（默认是访问域名，必须改，否则边缘 502），再把 `CF_SUB_AXISNOW_SNI` 设成这个端点域名。自己的调度域节点不受影响——它直连 Cloudflare 边缘，继续用链接里的 `domain=`。

**还要给端点域名申请一张公网证书，否则客户端会拒绝握手。** 新加的域默认由 AxisNow 的**租户私有 CA** 签证书（`issuer = Cyber Tenant <uuid> Intermediate CA`），浏览器和 mihomo/Clash Verge/Loon 都不信任它，节点表现为延迟 `0`、`---` 或证书报错——用 `curl -k` 反而测得通，很容易误判。解法是在 AxisNow 申请 Let's Encrypt 证书：`POST /certificates {"type":"application","domain":"你的主域.com"}` 会返回一条 DCV 委托 CNAME（形如 `_xxxxxxxx._acme-challenge.你的主域.com → 你的主域.com.<hash>.dcv.awsdns.io`），把它加到域名 DNS（Cloudflare 托管时代理状态必须选 **DNS only**，并关闭 CNAME 展平），再调 `POST /dcv_delegations/{uuid}/verify`。签发成功后边缘会换成公网 CA（Google Trust Services / LE）证书，**这条 CNAME 要长期保留**，续签不再依赖解析状态。

### 页面上的两步操作（v0.13.0 起）

主页两组各有一个总开关：**启用优选 IP 来源**关掉后订阅里不含任何优选 IP 节点（链接会写 `ipSources=none`，而不是留空——留空会被服务端当成"没传参数"回落到默认来源），关组前的多选组合会存进浏览器，重新打开即恢复；**启用 AxisNow 边缘市场**是提供商线路的独立开关，逻辑与前者对称，提供商按钮不再出现在「优选 IP 来源」里，避免同一个东西有两处入口。

边缘市场区块下面还有端点域名的自助配置：填「端点域名 + 回源域名」、保存一把或多把 Cloudflare API 令牌（只存末 4 位，可点选切换、可删除），然后：

- **配置回源** —— 发起/复用域名所有权验证，把 TXT 记录写进你的 Cloudflare（同名不同值时**报错而不是覆盖**），再创建端点域。已存在的一律跳过，可以反复点。

**两个域名框不用手填**（v0.15.0 起）：回源域名实时镜像首页那个域名输入框；端点域名按规则自动派生 —— `uscfxp.1100.loc.cc → uscfaxn.1100.loc.cc`（尾部 `fxp` 换成 `faxn`），其它命名退化成 `<原名>-axn.<父域>`。派生只是默认值，你可以改；改过并保存后，这个对应关系会记进 `endpoint.json` 的 `mappings`（最多 20 条），**下次换回旧服务器时取回原来的端点名**，不会又生成一个新域名去重新验证、重新签证书。填完 0.9 秒后自动保存，无需点「保存」。注意：自动保存只改本服务的下发配置，**不会**在 AxisNow 里建端点或签证书——换服务器后仍要点一次「配置回源」（证书若已是覆盖该父域的泛域名，「申请证书」会直接显示已就绪）。
- **申请证书** —— 先检测有没有能覆盖该端点域名的有效公网证书；有就原样返回，没有才提交申请、补 DCV CNAME、触发校验并最多等 20 秒，没签完就返回"签发中"，下次打开页面自动刷新状态。

令牌需要 **Zone / DNS / Edit** 权限即可，不需要账户级权限。

> 接第三方边缘意味着用户流量经过提供商的机房，并受其免费额度约束（超额可能被限速或清退）。这是市场的设计用途，但请自行判断是否适合你的业务。

## 订阅参数

基础格式：

```text
https://your-vps.example.com/{UUID}/sub?domain=your-worker.example.com
```

开启订阅混淆后，同一份订阅写成不透明参数串，服务端 base64url 解码后按下面的参数表处理（只解一层，内层的 `s` 会被丢弃）：

```text
https://your-vps.example.com/{UUID}/sub?s=ZG9tYWluPXlvdXItd29ya2VyLmV4YW1wbGUuY29t
```

| 参数 | 默认值 | 说明 |
| --- | --- | --- |
| `domain` | 必填 | 节点 TLS SNI、WS Host、XHTTP Host |
| `epd` | `yes` | 优选域名节点；仅显式 `no` 关闭 |
| `domainSources` | `default,community,official` | 优选域名分组 |
| `ipSources` | `vvhan,hostmonit,bestproxy` | 见上方「IP 优选来源」表的 22 个 key |
| `axisdns` | `on` | 选中 `axisnow` 来源时是否随 Clash 配置下发 `dns:` 段；`off` 或 `no` 只留节点不加解析器 |
| `ev` / `et` / `mess` | `yes` / `no` / `no` | VLESS / Trojan / VMess；全关时回退 VLESS |
| `tlsMode` | `std` | `std` 单端口、`all` 全端口、`sel` 按加密方式选择；列表里未标注端口的 IP 按此展开，已带端口的条目沿用源端口 |
| `tlsEnc` | `yes` | `std/sel` 下仅加密端口还是仅明文端口 |
| `ex` / `eg` | `no` / `no` | XHTTP / gRPC；gRPC 优先，都不开则 WebSocket |
| `tpl` | 无 | 内置模板名，见「内置订阅模板」；未知取值返回 400 |
| `path` | `/` | WS/XHTTP 路径 |
| `grpcServiceName` | `grpc-service` | gRPC 服务名 |
| `grpcMode` | `gun` | `gun` 或 `multi` |
| `grpcPortMode` | `443` | `443`、`80` 或 `both` |
| `ech` | `no` | 开启 ECH；未指定 `tlsMode` 时自动使用 443 |
| `customECHDomain` | `cloudflare-ech.com` | ECH 域名 |
| `customDNS` | `https://dns.joeyblog.eu.org/joeyblog` | ECH DoH 地址 |
| `ipv4` / `ipv6` | `yes` | 动态源 IP 版本过滤 |
| `ispMobile` / `ispUnicom` / `ispTelecom` | `yes` | 动态源运营商过滤 |
| `target` | `base64` | `base64`、`clash`、`surge`、`quantumult`、`sing-box`、`loon`、`providers`。`loon` 输出 `[Proxy]/[Proxy Group]/[Rule]` 带自动选择、故障转移、负载均衡(round-robin) 分组；`sing-box` 输出 selector+urltest；`quantumult` 当前只给 base64 节点列表（QX 无 XHTTP/gRPC 语法，不输出分组）。命中客户端表达不了的组合（sing-box+XHTTP、sing-box+gRPC multi、Loon+ECH）直接返回 400 说明原因，不做降级配置 |
| `piu` | 内置 GitHub 列表 | 旧版自定义列表地址或文本 |
| `epi` / `egi` / `dkby` / `grpcTls` | 兼容参数 | 仅在旧版分支或对应新参数缺席时生效 |

旧版订阅可显式使用 `ipSources=` 空值进入 `epi/egi/piu` 分支；服务端可用 `CF_SUB_ALLOW_LEGACY_SOURCES=false` 关闭。路径中的 UUID/Password 支持常见符号，生成链接时请进行 URL 百分号编码；服务端会拒绝空白、斜杠、问号和井号。

输出示例：

```bash
curl 'https://your-vps.example.com/11111111-2222-3333-4444-555555555555/sub?domain=worker.example.com&target=clash'
```

## 配置

完整配置见 [.env.example](.env.example)。常用项：

- `CF_SUB_HOST`：监听地址，默认 `0.0.0.0`。
- `CF_SUB_PORT`：服务端口，默认 `6699`；Compose 中同时作为宿主机对外端口。
- `CF_SUB_BASE_PATH`：URL 前缀，默认根路径；例如 `/cf`。
- `CF_SUB_DEFAULT_IP_SOURCES`：默认优选 IP 来源，逗号分隔。
- `CF_SUB_DEFAULT_DOMAIN_SOURCES`：默认优选域名来源，逗号分隔。
- `CF_SUB_PASSWORD`：管理页密码；留空表示开放管理页。
- `CF_SUB_SESSION_SECRET`：会话签名密钥；留空则每次启动随机生成。
- `CF_SUB_CREDENTIALS_FILE`：网页改密后的凭据文件，默认 `/var/lib/cf-vps-sub/credentials.json`。
- `CF_SUB_SESSION_TTL_HOURS`：登录有效期，默认 12 小时。
- `CF_SUB_COOKIE_SECURE`：HTTPS 部署时设为 `true`。
- `CF_SUB_REQUIRE_AUTH_SUB`：是否要求订阅也登录。
- `CF_SUB_OBFUSCATE_SUB`：订阅混淆的服务端默认值，默认 `true`；只决定页面生成的链接写法，服务端两种形式都接受。
- `CF_SUB_AXISNOW_HOSTS`：AxisNow 调度域，逗号分隔最多 5 个；留空即关闭该来源。
- `CF_SUB_AXISNOW_NAMESERVER`：写进 mihomo `dns:` 段的解析器，默认 `223.5.5.5`。
- `CF_SUB_AXISNOW_FORCE`：`true` 时所有链接自动附带调度域节点，默认 `false`。
- `CF_SUB_AXISNOW_SNI`：提供商节点的 SNI/Host（你在 AxisNow 注册的端点域名）。**只在设置页没填端点域名时生效**——页面上的值优先，否则你在 UI 里改了却不生效、还看不出来。`/api/status` 的 `axisnow.sni_source` 会写明当前生效值来自「页面」还是「环境变量」。留空且页面也没填时，提供商线路沿用链接里的 `domain=`，实际连不通。
- `CF_SUB_AXISNOW_STORE`：API 密钥文件位置，默认 `/var/lib/cf-vps-sub/axisnow.json`。
- `CF_SUB_TEMPLATE_FORMAT`：模板订阅的服务端默认格式，默认 `false`（全内联，兼容所有客户端）；`true` 才用 proxy-providers。页面开关和链接上的 `fmt=new|old` 都能覆盖它。
- `CF_SUB_INLINE_RULESETS`：旧格式是否内联远程规则集，默认 `false`；`true` 时由 VPS 抓取公开规则文件展开成 `rules:`，链接上的 `rs=inline|none` 可覆盖。
- `CF_SUB_MAX_NODES`：最终节点上限，默认 5000。
- `CF_SUB_MAX_SOURCE_ENTRIES`：所有 IP 源合计条目上限，默认 5000。
- `CF_SUB_UPSTREAM_TIMEOUT_SECS`：单次上游请求超时，默认 6 秒。
- `CF_SUB_VPS789_CACHE_TTL_SECS`：VPS789 成功缓存时间，默认 600 秒。
- `CF_SUB_DYNAMIC_API/TOKEN/SECRET`：覆盖动态优选上游参数。原脚本内置的公共参数当前可能返回“密钥错误”，需要向 Uouin 申请开放 API 后再启用 `dynamic` 源。

## 从源码构建

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --all-targets --locked
cargo build --release --locked --bin cf-vps-sub
```

GitHub Actions 在 Ubuntu 上执行格式、Clippy、测试和 Release 构建。推送 `v*` 标签时生成 `x86_64-unknown-linux-gnu` 与 `aarch64-unknown-linux-gnu` 压缩包及 SHA256 校验文件。

## 与原 Worker 的差异

- 移除 Cloudflare Cache API，改为进程内缓存；重启后旧缓存会丢失。
- 修复原脚本 CSRF 校验未等待、调试接口无鉴权、任意 URL 抓取和前端正则语法问题。
- 自定义 URL 抓取加入 DNS/IP 校验、重定向校验、超时和响应体上限。
- 多源结果按固定顺序输出，避免并发完成顺序改变订阅字节。
- 来源条目和节点数量默认截断到 5000，可在配置中调整。
- Clash 输出区分 WS/XHTTP/gRPC，VMess 使用独立客户端字段；XHTTP 需要支持该传输的 Clash Meta 版本。Surge 对 XHTTP/gRPC 的支持取决于客户端版本。
- 管理页、二维码库和装饰脚本均本地提供，不依赖第三方 CDN。

## 安全说明

订阅链接默认包含你填写的 UUID/密码和节点配置。不要把完整订阅 URL 粘贴到不可信平台。调试接口仅在配置密码并登录后开放；建议始终使用 HTTPS，并为反代单独设置请求体大小和访问控制。
