// ===== 背景墙功能 =====
        // 背景图URL（可替换为你喜欢的furry图片地址）
        // 随机背景墙API（每次刷新自动换图）
        // 主API：UAPI furry分类随机图
        const BG_IMAGE_URL = 'https://uapis.cn/api/v1/random/image?category=furry';
        // 备用API（主API失败时尝试）
        const BG_IMAGE_URL_FALLBACK = 'https://imgapi.lie.moe/random';
        let bgEnabled = true;
        let bgLoaded = false;

        // 初始化背景墙
        function initBackground() {
            // 读取本地存储的偏好
            const saved = localStorage.getItem('bgEnabled');
            if (saved !== null) {
                bgEnabled = saved === 'true';
            }
            applyBackground();
        }

        // 同步文档高度：用卡片内容高度（而非照片高度）来决定 body 最小高度，
        // 确保页面滚动区域刚好等于内容总长度，内容结束后不再有多余空白可滑
        function syncDocHeight() {
            const bgWall = document.getElementById('bg-wall');
            const mainContainer = document.querySelector('.container');
            if (!bgWall || !bgEnabled || bgWall.classList.contains('hidden')) {
                document.body.style.minHeight = '';
                return;
            }
            requestAnimationFrame(function () {
                // 取内容实际高度，保证滚动区域 = 卡片总长
                const contentHeight = mainContainer ? mainContainer.getBoundingClientRect().height : 0;
                document.body.style.minHeight = Math.max(contentHeight, window.innerHeight) + 'px';
            });
        }

        // 视口宽度变化时照片渲染高度会变，去抖后重算一次
        let bgResizeTimer = null;
        window.addEventListener('resize', function () {
            clearTimeout(bgResizeTimer);
            bgResizeTimer = setTimeout(syncDocHeight, 150);
        });

        // 应用背景墙
        function applyBackground() {
            const bgWall = document.getElementById('bg-wall');
            const bgSwitch = document.getElementById('bgSwitch');

            if (!bgEnabled) {
                // 背景关闭：隐藏背景图，card恢复完全不透明
                document.body.style.minHeight = '';
                bgWall.classList.add('hidden');
                bgSwitch.classList.remove('active');
                document.body.classList.add('no-bg');
                // 恢复card背景为完全不透明
                document.querySelectorAll('.card').forEach(card => {
                    card.style.background = '';
                });
                return;
            }

            // 背景开启
            document.body.classList.remove('no-bg');
            bgSwitch.classList.add('active');

            // 如果已经加载过，直接显示
            if (bgLoaded) {
                bgWall.classList.remove('hidden');
                syncDocHeight();
                return;
            }

            // 加载背景图
            const img = new Image();
            img.onload = function() {
                bgLoaded = true;
                // 设置背景图时也加时间戳
                const bgUrl = BG_IMAGE_URL + (BG_IMAGE_URL.indexOf('?') >= 0 ? '&' : '?') + 't=' + Date.now();
                bgWall.style.backgroundImage = "url('" + bgUrl + "')";
                // 按真实图片比例覆盖占位比例，保证完整显示且高度准确
                bgWall.style.aspectRatio = img.naturalWidth + ' / ' + Math.max(1, img.naturalHeight);
                bgWall.classList.remove('hidden');
                syncDocHeight();
                console.log('背景图加载成功');
            };
            img.onerror = function() {
                // 主API加载失败，尝试备用API
                console.log('主背景API加载失败，尝试备用API...');
                const img2 = new Image();
                img2.onload = function() {
                    bgLoaded = true;
                    // 切换使用备用API
                    const fallbackUrl = BG_IMAGE_URL_FALLBACK + (BG_IMAGE_URL_FALLBACK.indexOf('?') >= 0 ? '&' : '?') + 't=' + Date.now();
                    bgWall.style.backgroundImage = "url('" + fallbackUrl + "')";
                    bgWall.style.aspectRatio = img2.naturalWidth + ' / ' + Math.max(1, img2.naturalHeight);
                    bgWall.classList.remove('hidden');
                    syncDocHeight();
                    console.log('备用背景API加载成功');
                };
                img2.onerror = function() {
                    // 备用API也失败：停止加载，不显示背景
                    bgLoaded = false;
                    document.body.style.minHeight = '';
                    bgWall.classList.add('hidden');
                    console.log('备用背景API也加载失败，已禁用背景');
                    bgEnabled = false;
                    localStorage.setItem('bgEnabled', 'false');
                    bgSwitch.classList.remove('active');
                };
                img2.src = BG_IMAGE_URL_FALLBACK + (BG_IMAGE_URL_FALLBACK.indexOf('?') >= 0 ? '&' : '?') + 't=' + Date.now();
            };
            // 添加时间戳防止缓存，确保每次刷新获取新图
            const cacheBustUrl = BG_IMAGE_URL + (BG_IMAGE_URL.indexOf('?') >= 0 ? '&' : '?') + 't=' + Date.now();
            img.src = cacheBustUrl;
        }

        // 切换背景墙开关
        function toggleBackground() {
            bgEnabled = !bgEnabled;
            localStorage.setItem('bgEnabled', bgEnabled.toString());
            if (bgEnabled) {
                // 重新打开背景时尝试加载（如果之前失败过，bgLoaded为false会重新请求）
                bgLoaded = false;
                applyBackground();
            } else {
                applyBackground(); // 这会走bgEnabled=false的分支，隐藏背景
            }
        }

        // 退出登录：跳转到服务端退出路由，清除 Cookie 后返回登录页
        function logout() {
            fetch('mm-logout', {
                method: 'POST',
                credentials: 'same-origin',
                headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
                body: new URLSearchParams({ csrf_token: document.querySelector('meta[name="csrf-token"]').content })
            }).then(function (response) {
                if (response.ok) window.location.href = (document.querySelector('meta[name="base-path"]').content || '') + '/';
            });
        }

        function ipSourceInputId(key) {
            return 'ipSource' + key.charAt(0).toUpperCase() + key.slice(1);
        }

        function renderSourceOptions() {
            const container = document.getElementById('ipSourceOptions');
            const meta = document.querySelector('meta[name="ip-source-options"]');
            if (!container || !meta) return;
            let options = [];
            try { options = JSON.parse(meta.content); } catch (error) { return; }
            container.innerHTML = '';
            options.forEach(function (option) {
                // 提供商线路由下面的「启用 AxisNow 边缘市场」开关控制，不在这里重复出现
                if (option.key === 'market') return;
                const button = document.createElement('button');
                button.type = 'button';
                button.className = 'tls-mode-btn';
                button.setAttribute('data-source', option.key);
                button.setAttribute('data-action', 'toggleIPSource');
                button.setAttribute('data-args', JSON.stringify([option.key]));
                button.textContent = option.label;
                container.appendChild(button);
                const input = document.createElement('input');
                input.type = 'hidden';
                input.id = ipSourceInputId(option.key);
                container.appendChild(input);
            });
        }

        function showPage(page, persist) {
            const home = document.getElementById('homePage');
            const settings = document.getElementById('settingsPage');
            const homeTab = document.getElementById('homeTab');
            const settingsTab = document.getElementById('settingsTab');
            if (!home || !settings) return;
            const showSettings = page === 'settings';
            home.hidden = showSettings;
            settings.hidden = !showSettings;
            homeTab.classList.toggle('active', !showSettings);
            settingsTab.classList.toggle('active', showSettings);
            homeTab.setAttribute('aria-selected', String(!showSettings));
            settingsTab.setAttribute('aria-selected', String(showSettings));
            if (persist !== false) {
                try { localStorage.setItem('cfSubPage', showSettings ? 'settings' : 'home'); } catch (error) {}
            }
            if (showSettings) { loadAxisnowStatus(); } else { loadMarket(); loadEndpointPanel(false); }
            window.scrollTo({ top: 0, behavior: 'smooth' });
        }

        async function checkUpdate() {
            const status = document.getElementById('updateStatus');
            if (!status) return;
            status.textContent = '正在检查最新 Release…';
            try {
                const response = await fetch('api/update', { credentials: 'same-origin', headers: { 'Accept': 'application/json' } });
                const data = await response.json();
                if (!response.ok) throw new Error(data.error || '检查失败');
                status.textContent = data.update_available
                    ? `发现新版本 ${data.latest}，当前为 ${data.current}。请运行 sudo c 并选择 12 更新。`
                    : `当前已是最新版本 ${data.current}。`;
            } catch (error) {
                status.textContent = '检查更新失败：' + error.message;
            }
        }

        async function changePassword() {
            const status = document.getElementById('passwordStatus');
            const enabled = document.querySelector('meta[name="password-enabled"]');
            if (enabled && enabled.content !== 'true') {
                if (status) status.textContent = '当前未启用密码，请先运行 sudo c 并选择 8 设置密码。';
                return;
            }
            const first = document.getElementById('newPassword').value;
            const second = document.getElementById('confirmPassword').value;
            if (!first || first !== second) {
                if (status) status.textContent = '两次密码不一致或密码为空。';
                return;
            }
            if (first.length < 8) {
                if (status) status.textContent = '密码至少需要 8 个字符。';
                return;
            }
            try {
                const response = await fetch('api/password', {
                    method: 'POST',
                    credentials: 'same-origin',
                    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
                    body: new URLSearchParams({
                        csrf_token: document.querySelector('meta[name="csrf-token"]').content,
                        new_password: first
                    })
                });
                const data = await response.json();
                if (!response.ok) throw new Error(data.error || '修改失败');
                if (status) status.textContent = '密码已更新，正在返回登录页…';
                setTimeout(function () { window.location.href = (document.querySelector('meta[name="base-path"]').content || '') + '/'; }, 800);
            } catch (error) {
                if (status) status.textContent = '修改失败：' + error.message;
            }
        }

        async function loadAxisnowStatus() {
            const hosts = document.getElementById('axisnowHosts');
            if (!hosts) return;
            const force = document.getElementById('axisnowForce');
            const state = document.getElementById('axisnowTokenState');
            try {
                const response = await fetch('api/status', { credentials: 'same-origin' });
                if (!response.ok) {
                    hosts.textContent = '登录后查看';
                    return;
                }
                const data = await response.json();
                const ax = data.axisnow || {};
                hosts.textContent = (ax.hosts && ax.hosts.length)
                    ? ax.hosts.join(' ， ')
                    : '未配置（CF_SUB_AXISNOW_HOSTS 留空）';
                if (force) {
                    force.textContent = ax.force
                        ? '已开启：所有订阅链接自动附带调度域节点'
                        : '未开启：仅勾选该来源的链接生效';
                }
                if (state) {
                    state.textContent = ax.token_configured
                        ? ('已保存，尾号 ' + ax.token_tail)
                        : '未保存';
                }
            } catch (error) {
                hosts.textContent = '读取失败：' + error.message;
            }
        }

        function axisnowCsrf() {
            const meta = document.querySelector('meta[name="csrf-token"]');
            return meta ? meta.content : '';
        }

        async function saveAxisnowToken() {
            const status = document.getElementById('axisnowStatus');
            const box = document.getElementById('axisnowToken');
            const value = box ? box.value.trim() : '';
            if (value.length > 4096) {
                if (status) status.textContent = '密钥过长，请确认粘贴完整。';
                return;
            }
            try {
                const response = await fetch('api/axisnow-token', {
                    method: 'POST',
                    credentials: 'same-origin',
                    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
                    body: new URLSearchParams({ csrf_token: axisnowCsrf(), token: value })
                });
                const data = await response.json();
                if (!response.ok || !data.ok) {
                    throw new Error(data.error || data.message || '保存失败');
                }
                if (box) box.value = '';
                if (status) {
                    status.textContent = data.configured
                        ? ('已保存，尾号 ' + data.tail + '。输入框已清空。')
                        : '已清除服务器上保存的密钥。';
                }
                loadAxisnowStatus();
            } catch (error) {
                if (status) status.textContent = '保存失败：' + error.message;
            }
        }

        async function testAxisnowToken() {
            const status = document.getElementById('axisnowStatus');
            if (status) status.textContent = '正在连接 AxisNow…';
            try {
                const response = await fetch('api/axisnow-test', {
                    method: 'POST',
                    credentials: 'same-origin',
                    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
                    body: new URLSearchParams({ csrf_token: axisnowCsrf() })
                });
                const data = await response.json();
                if (!response.ok) throw new Error(data.error || '请求失败');
                if (status) {
                    status.textContent = data.ok
                        ? ('连接正常：令牌「' + (data.name || '-') + '」状态 ' + (data.status || 'active') + '。')
                        : ('不通：' + (data.reason || '未知原因') + (data.code ? '（错误码 ' + data.code + '）' : ''));
                }
            } catch (error) {
                if (status) status.textContent = '测试失败：' + error.message;
            }
        }

        async function loadMarket() {
            const box = document.getElementById('marketOptions');
            const status = document.getElementById('marketStatus');
            if (!box) return;
            try {
                // 市场列表要经服务器转请求 AxisNow，卡住时不能一直停在「正在读取」
                const controller = new AbortController();
                const timer = setTimeout(function () { controller.abort(); }, 15000);
                const response = await fetch('api/market', {
                    credentials: 'same-origin',
                    headers: { 'Accept': 'application/json' },
                    signal: controller.signal
                });
                clearTimeout(timer);
                if (response.status === 404) {
                    if (status) status.textContent = '登录后才能读取边缘市场。';
                    return;
                }
                const data = await response.json();
                if (!data.ok) throw new Error(data.error || '读取失败');
                const items = data.items || [];
                // 首次进入时后台还在 ping，补一次轮询把数字填上；只补一次，避免循环打接口
                if (items.some(function (item) { return !item.latency_known; })) {
                    if (!marketPingRetried) {
                        marketPingRetried = true;
                        setTimeout(function () { loadMarket(); }, 5000);
                    }
                } else {
                    marketPingRetried = false;
                }
                // 边缘真握手是后台跑的，第一次进页面时多半还没结果
                if (items.some(function (item) { return item.endpoint && item.selected && !item.edge_known; })) {
                    if (!marketEdgeRetried) {
                        marketEdgeRetried = true;
                        setTimeout(function () { loadMarket(); }, 6000);
                    }
                } else {
                    marketEdgeRetried = false;
                }
                box.innerHTML = '';
                items.forEach(function (item) {
                    const button = document.createElement('button');
                    button.type = 'button';
                    button.className = 'tls-mode-btn' + (item.selected ? ' active' : '');
                    button.setAttribute('data-action', 'toggleMarketProvider');
                    button.setAttribute('data-args', JSON.stringify([item.uuid, !item.selected, item.invite_code || '']));
                    const ping = item.latency_ms
                        ? (item.latency_ms + 'ms')
                        : (item.latency_known ? '不可测' : '测速中');
                    // 边缘列是真握手结果：私有CA 的线路客户端一律连不上，光看延迟看不出来
                    const edge = !item.endpoint
                        ? '未配端点域名'
                        : (item.edge ? item.edge_label : '待测');
                    button.textContent = item.name + ' · ' + item.quota + ' · ' + ping + ' · ' + edge;
                    button.title = (item.title || '') + '\n' + String(item.description || '').slice(0, 200)
                        + '\n订阅人数 ' + item.subscribed_count + '\n调度域 ' + (item.domains || []).join('，')
                        + '\n延迟为服务器到该边缘的 ICMP 平均 RTT，不代表你本地到边缘的延迟'
                        + '\n边缘为真握手结果：用端点域名 ' + (item.endpoint || '未设置')
                        + ' 连接该边缘并校验证书链（不跳过验证）';
                    box.appendChild(button);
                });
                if (status) {
                    const chosen = items.filter(function (item) { return item.selected; });
                    const counted = chosen.filter(function (item) { return item.edge; });
                    const good = counted.filter(function (item) { return item.edge === 'reachable'; }).length;
                    const bad = counted.filter(function (item) { return item.edge === 'private-ca'; }).length;
                    const dead = counted.filter(function (item) { return item.edge === 'unreachable'; }).length;
                    let tail = '';
                    if (counted.length) {
                        tail = ' 边缘实测：可用 ' + good + '，私有CA ' + bad + '，不通 ' + dead + '。';
                        if (bad) tail += ' 私有CA 的线路客户端会全部连不上，先点「申请证书」。';
                        if (dead) tail += ' 不通的多为该提供商没给你的端点域名开线路，取消选择即可。';
                    }
                    status.textContent = chosen.length
                        ? ('已选 ' + chosen.length + ' 个提供商，订阅文件里会生成「' + data.group + '」分组。' + tail)
                        : ('共 ' + items.length + ' 个提供商，当前未选择。');
                }
            } catch (error) {
                if (status) status.textContent = '读取边缘市场失败：' + error.message;
            }
        }

        let endpointMappings = {};
        let endpointAuto = '';
        let endpointSaved = '';
        let endpointTimer = null;

        function isHost(value) {
            return value.length > 3
                && value.length <= 253
                && value.includes('.')
                && /^[a-z0-9]([a-z0-9._-]*[a-z0-9])?$/.test(value);
        }

        // 与后端 endpoint::derive_endpoint 保持一致：uscfxp -> uscfaxn，其余加 -axn
        function deriveEndpoint(origin) {
            const at = origin.indexOf('.');
            if (at <= 0) return '';
            const label = origin.slice(0, at);
            const parent = origin.slice(at + 1);
            if (!parent.includes('.')) return '';
            let base;
            if (label.endsWith('axn')) base = label;
            else if (label.endsWith('fxp')) base = label.slice(0, -3) + 'faxn';
            else base = label + '-axn';
            if (base.length > 63) return '';
            return base + '.' + parent;
        }

        function syncEndpointFromOrigin() {
            const home = document.getElementById('domain');
            const originBox = document.getElementById('endpointOrigin');
            const domainBox = document.getElementById('endpointDomain');
            if (!home || !originBox || !domainBox) return;
            const origin = home.value.trim().toLowerCase();
            originBox.value = origin;
            if (!origin) return;
            const auto = endpointMappings[origin] || deriveEndpoint(origin);
            const current = domainBox.value.trim();
            // 用户手改过的值不覆盖；只有空着或还是我们上次填的才自动跟
            if (auto && (current === '' || current === endpointAuto)) {
                domainBox.value = auto;
            }
            endpointAuto = auto;
            clearTimeout(endpointTimer);
            endpointTimer = setTimeout(autoSaveEndpoint, 900);
            // 换了域名就等于换了机器，旧域名上攒下来的结论不能接着用
            setupForced = false;
            originChecked = '';
            refreshSetupBtn();
            if (endpointChecks[origin]) paintOriginHint(origin); else scheduleOriginCheck();
        }

        async function autoSaveEndpoint() {
            const domain = (document.getElementById('endpointDomain').value || '').trim().toLowerCase();
            const origin = (document.getElementById('endpointOrigin').value || '').trim().toLowerCase();
            const key = domain + '|' + origin;
            if (!isHost(domain) || !isHost(origin) || key === endpointSaved) return;
            try {
                const data = await postEndpoint('api/endpoint', { domain: domain, origin: origin });
                endpointSaved = key;
                endpointMappings[origin] = domain;
                // 保存成功后重新认领这个值，否则切到别的源站时不会被自动替换
                endpointAuto = domain;
                endpointNote('已自动保存：提供商节点 SNI = ' + (data.sni_in_use || domain)
                    + '（来自' + (data.sni_source || '页面') + '）。' + originNote(data)
                    + '换服务器后请再点一次「配置回源」。');
            } catch (error) {
                endpointNote('端点自动保存失败：' + error.message);
            }
        }

        function setupEndpointSync() {
            const home = document.getElementById('domain');
            const domainBox = document.getElementById('endpointDomain');
            const pathBox = document.getElementById('customPath');
            if (home) home.addEventListener('input', syncEndpointFromOrigin);
            if (pathBox) {
                pathBox.addEventListener('change', function () { originChecked = ''; scheduleOriginCheck(); });
            }
            if (domainBox) {
                domainBox.addEventListener('input', function () { endpointAuto = ''; });
            }
        }

        let cfPicked = '';
        let marketPingRetried = false;
        let marketEdgeRetried = false;

        async function verifyMarketEdges() {
            const btn = document.getElementById('marketVerifyBtn');
            const status = document.getElementById('marketStatus');
            if (btn) btn.disabled = true;
            if (status) status.textContent = '正在用端点域名对每个提供商边缘做真握手（校验证书链，不跳过验证）…';
            try {
                const data = await postEndpoint('api/market-verify', {});
                const lines = (data.items || []).map(function (item) {
                    return item.label + ' ' + item.host;
                });
                if (status) {
                    status.textContent = '边缘实测（SNI ' + data.sni + '）：可用 ' + data.usable
                        + ' / ' + data.total + ' —— ' + lines.join('；');
                }
            } catch (error) {
                if (status) status.textContent = '边缘实测失败：' + error.message;
            } finally {
                if (btn) btn.disabled = false;
                marketEdgeRetried = true;
                loadMarket();
            }
        }
        // origin -> 最近一次回源体检结论，来源是后端映射表和本页探测
        let endpointChecks = {};
        let originTimer = null;
        let originChecked = '';
        let setupForced = false;

        function checkMark(level) {
            if (level === 'live') return '✅';
            if (level === 'dead') return '❌';
            if (level === 'unknown') return '⚠️';
            return '';
        }

        function noteKind(text) {
            const box = document.getElementById('endpointStatus');
            if (!box) return;
            box.classList.toggle('bad', text.indexOf('❌') >= 0);
            box.classList.toggle('warn', text.indexOf('⚠️') >= 0);
        }

        function originHint(text, kind) {
            const box = document.getElementById('domainHint');
            if (!box) return;
            box.textContent = text || '';
            box.classList.toggle('bad', kind === 'bad');
            box.classList.toggle('warn', kind === 'warn');
        }

        function currentPath() {
            const box = document.getElementById('customPath');
            return box && box.value ? box.value : '/';
        }

        function scheduleOriginCheck() {
            const home = document.getElementById('domain');
            if (!home) return;
            const origin = home.value.trim().toLowerCase();
            if (!isHost(origin)) { originHint(''); return; }
            const key = origin + '|' + currentPath();
            if (key === originChecked) return;
            clearTimeout(originTimer);
            originTimer = setTimeout(function () { runOriginCheck(key); }, 1200);
        }

        async function runOriginCheck(key) {
            const at = key.indexOf('|');
            const origin = key.slice(0, at);
            const path = key.slice(at + 1);
            originHint('正在体检回源 ' + origin + ' 上有没有 ' + path + '…', '');
            try {
                const data = await postEndpoint('api/origin-check', { domain: origin, path: path });
                originChecked = key;
                endpointChecks[origin] = data.checked;
                paintOriginHint(origin);
            } catch (error) {
                originHint('回源体检没做成：' + error.message, 'warn');
            }
        }

        // 回源域名是这次最容易搞错的一栏：换服务器后首页留着旧域名，
        // 提供商节点会整组不通，而旧面板只会显示「证书已就绪」。
        function paintOriginHint(origin) {
            const hit = endpointChecks[origin];
            const saved = (endpointSaved || '').split('|');
            const parts = [];
            // 「证据不足」这类结论只在接口里留着，不在页面上刷屏
            if (hit && (hit.level === 'live' || hit.level === 'dead')) {
                parts.push(hit.mark + ' ' + (hit.summary || '回源体检：' + hit.level));
            }
            if (saved.length === 2 && saved[1] && saved[1] !== origin) {
                parts.push('⚠️ 提供商回源还指着 ' + saved[1] + '，改完记得点「配置回源」。');
            }
            originHint(parts.join(' '), hit && hit.level === 'dead' ? 'bad' : (parts.length ? 'warn' : ''));
            refreshSetupBtn();
        }

        function refreshSetupBtn() {
            const btn = document.querySelector('[data-action="runEndpointSetup"]');
            if (!btn) return;
            const origin = ((document.getElementById('endpointOrigin') || {}).value || '').trim().toLowerCase();
            const hit = endpointChecks[origin];
            if (hit && hit.level === 'dead') {
                btn.textContent = setupForced ? '回源可疑，确认写入' : '⚠️ 回源疑似无服务';
            } else {
                btn.textContent = '配置回源';
            }
        }

        function verifyLine(verify) {
            if (!verify || !verify.level) return '';
            // 证据不足时不往页面上倒一长段探测细节
            if (verify.level === 'unknown') return '';
            return ' 回源体检：' + verify.mark + ' ' + verify.summary;
        }

        let linkTimer = null;
        let linkChecked = '';

        // 每次生成链接都自动跑一遍：服务端用和客户端完全相同的路径把这条链接渲染出来再核对，
        // 勾了却被丢掉的参数、空分组、指不到节点的分组、提供商没有 SNI 都会当场列出来。
        function scheduleLinkCheck(link) {
            if (!link || linkChecked === link) return;
            clearTimeout(linkTimer);
            paintLinkCheck([{ severity: 'info', mark: '⏳', text: '正在按客户端的方式生成这条链接并自检…' }], null);
            linkTimer = setTimeout(function () { runLinkCheck(link); }, 250);
        }

        async function runLinkCheck(link) {
            try {
                const data = await postEndpoint('api/link-check', { link: link });
                linkChecked = link;
                paintLinkCheck(data.findings || [], data.bytes);
            } catch (error) {
                paintLinkCheck([{ severity: 'warn', mark: '⚠️', text: '自检没做成：' + error.message }], null);
            }
        }

        function paintLinkCheck(findings, bytes) {
            const box = document.getElementById('linkCheck');
            if (!box) return;
            const list = findings || [];
            const bad = list.filter(function (item) { return item.severity === 'bad'; });
            const warn = list.filter(function (item) { return item.severity === 'warn'; });
            box.style.display = 'block';
            box.classList.toggle('bad', bad.length > 0);
            box.classList.toggle('warn', !bad.length && warn.length > 0);
            box.textContent = '';
            const head = document.createElement('div');
            const size = typeof bytes === 'number' ? '（订阅 ' + Math.round(bytes / 1024) + ' KB）' : '';
            head.textContent = bad.length
                ? '❌ 自检发现 ' + bad.length + ' 处会让节点不通的问题' + size
                : (warn.length ? '⚠️ 自检通过，但有 ' + warn.length + ' 处和你的预期可能不符' + size
                    : '✅ 自检通过' + size);
            box.appendChild(head);
            list.forEach(function (item) {
                const line = document.createElement('div');
                line.textContent = item.mark + ' ' + item.text;
                box.appendChild(line);
            });
        }

        // 保存端点映射时，后端会带上这个回源域名已知的体检结论；已知是错的就必须在这里说
        function originNote(data) {
            if (data.origin_check === 'dead') {
                return '❌ 这个回源域名体检不通过：' + (data.origin_check_text || '') + ' ';
            }
            if (data.origin_check === 'live') {
                return '✅ 这个回源域名体检验证过。 ';
            }
            return '';
        }

        function rememberCheck(verify) {
            if (!verify || !verify.level) return;
            const origin = (verify.signals && verify.signals.origin) || '';
            if (origin) endpointChecks[origin] = verify;
        }

        function endpointNote(text) {
            const box = document.getElementById('endpointStatus');
            if (!box) return;
            box.textContent = text;
            noteKind(text);
        }

        async function postEndpoint(action, fields) {
            const body = new URLSearchParams(fields || {});
            body.set('csrf_token', axisnowCsrf());
            const response = await fetch(action, {
                method: 'POST',
                credentials: 'same-origin',
                headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
                body: body
            });
            const data = await response.json();
            if (!response.ok || data.ok !== true) {
                const error = new Error(data.reason || data.error || ('HTTP ' + response.status));
                // 调用方要靠 need_force 区分「体检挡住」和「真失败」，别把载荷丢了
                error.payload = data;
                throw error;
            }
            return data;
        }

        function renderSteps(steps) {
            return (steps || []).map(function (item) {
                return Object.keys(item).map(function (key) {
                    return key === 'step' ? item[key] : ('：' + item[key]);
                }).join('');
            }).join('；');
        }

        async function saveEndpointFields() {
            const domain = (document.getElementById('endpointDomain').value || '').trim();
            const origin = (document.getElementById('endpointOrigin').value || '').trim();
            if (!domain || !origin) { endpointNote('端点域名和回源域名都要填。'); return; }
            endpointNote('保存中…');
            try {
                const data = await postEndpoint('api/endpoint', { domain: domain, origin: origin });
                endpointNote('已保存。提供商节点会用 ' + (data.sni_in_use || domain) + ' 作为 SNI/Host。' + originNote(data));
                loadEndpointPanel(true);
            } catch (error) {
                endpointNote('保存失败：' + error.message);
            }
        }

        async function saveCfToken() {
            const box = document.getElementById('cfToken');
            const value = (box.value || '').trim();
            if (!value) { endpointNote('先粘贴一把 Cloudflare 令牌。'); return; }
            endpointNote('保存并校验令牌中…');
            try {
                const data = await postEndpoint('api/cf-token', {
                    token: value,
                    label: (document.getElementById('cfLabel').value || '').trim()
                });
                box.value = '';
                document.getElementById('cfLabel').value = '';
                cfPicked = data.uuid;
                const zones = data.zones || [];
                endpointNote('令牌已保存（末 4 位 ' + data.tail + '），可见区域：'
                    + (zones.length ? zones.join('、') : '无（权限不足或没有区域）'));
                loadEndpointPanel(true);
            } catch (error) {
                endpointNote('令牌已保存，但校验失败：' + error.message);
                loadEndpointPanel(false);
            }
        }

        function pickCfToken(uuid) {
            cfPicked = uuid;
            loadEndpointPanel(true);
        }

        async function removeCfToken(uuid) {
            try {
                await postEndpoint('api/cf-token-remove', { uuid: uuid });
                if (cfPicked === uuid) cfPicked = '';
                loadEndpointPanel(false);
            } catch (error) {
                endpointNote('删除失败：' + error.message);
            }
        }

        async function runEndpointSetup() {
            endpointNote('配置回源中：先体检回源上有没有你的服务，再校验所有权、补 TXT、建端点域…');
            try {
                const data = await postEndpoint('api/endpoint-setup', {
                    uuid: cfPicked,
                    path: currentPath(),
                    force: setupForced ? '1' : ''
                });
                setupForced = false;
                rememberCheck(data.verify);
                endpointNote('回源配置完成 —— ' + renderSteps(data.steps) + verifyLine(data.verify));
                loadEndpointPanel(true);
            } catch (error) {
                const hit = error.payload && error.payload.need_force;
                if (hit) {
                    setupForced = true;
                    rememberCheck(error.payload.verify);
                    endpointNote('❌ 没有写入 AxisNow：' + error.payload.reason
                        + ' 确认这台机器上就是你的代理服务器、只是想强行写入的话，再点一次这个按钮。');
                    refreshSetupBtn();
                } else {
                    endpointNote('配置回源失败：' + error.message);
                }
            }
        }

        async function runCertIssue() {
            const btn = document.getElementById('certIssueBtn');
            if (btn) btn.disabled = true;
            endpointNote('申请证书中：补 DCV CNAME、触发校验、等待签发（最多约 20 秒）…');
            try {
                const data = await postEndpoint('api/cert-issue', { uuid: cfPicked });
                if (data.state === 'valid') {
                    const cert = data.cert || {};
                    const until = cert.expire ? new Date(cert.expire * 1000).toLocaleDateString() : '未知';
                    endpointNote('证书可用 —— 颁发者 ' + (cert.organization || cert.issuer || '公网 CA')
                        + '，到期 ' + until + '。' + renderSteps(data.steps));
                } else {
                    endpointNote('签发进行中（' + data.state + '）—— ' + renderSteps(data.steps)
                        + '。稍后重新打开本页会自动刷新状态。');
                }
            } catch (error) {
                endpointNote('申请证书失败：' + error.message);
            } finally {
                if (btn) btn.disabled = false;
                loadEndpointPanel(true);
            }
        }

        async function loadEndpointPanel(deep) {
            const note = document.getElementById('endpointStatus');
            const controller = new AbortController();
            const timer = setTimeout(function () { controller.abort(); }, 25000);
            try {
                const response = await fetch('api/endpoint-status?deep=' + (deep ? '1' : '0'), {
                    credentials: 'same-origin',
                    headers: { 'Accept': 'application/json' },
                    signal: controller.signal
                });
                if (response.status === 404) {
                    if (note) note.textContent = '登录后才能读取端点状态。';
                    return;
                }
                const data = await response.json();
                if (!data.ok) throw new Error(data.error || '读取失败');
                const domainBox = document.getElementById('endpointDomain');
                const originBox = document.getElementById('endpointOrigin');
                if (domainBox && !domainBox.value) domainBox.value = data.domain || '';
                if (originBox && !originBox.value) originBox.value = data.origin || '';
                renderCfTokens(data.cf_tokens || []);
                (data.mappings || []).forEach(function (item) {
                    endpointMappings[item.origin] = item.domain;
                    if (item.check) {
                        endpointChecks[item.origin] = {
                            level: item.check,
                            summary: item.check_text,
                            mark: checkMark(item.check)
                        };
                    }
                });
                if (data.check && data.check.origin && data.check.check) {
                    endpointChecks[data.check.origin] = {
                        level: data.check.check,
                        summary: data.check.check_text,
                        mark: checkMark(data.check.check)
                    };
                }
                endpointSaved = (data.domain || '') + '|' + (data.origin || '');
                const home = document.getElementById('domain');
                const shown = ((home && home.value) || data.origin || '').trim().toLowerCase();
                if (shown) paintOriginHint(shown);
                const cert = data.cert || {};
                const btn = document.getElementById('certIssueBtn');
                if (btn) {
                    btn.textContent = cert.state === 'valid' ? '证书已就绪' : '申请证书';
                    btn.classList.toggle('active', cert.state === 'valid');
                }
                if (cert.state === 'valid' && note) {
                    const until = cert.expire ? new Date(cert.expire * 1000).toLocaleDateString() : '未知';
                    note.textContent = '端点 ' + (data.domain || '-') + '，回源 ' + (data.origin || '-')
                        + '，生效 SNI ' + (data.sni_in_use || '-') + '（来自' + (data.sni_source || '未设置') + '）'
                        + '，所有权 ' + (data.verified || '-') + '，证书有效（'
                        + (cert.organization || cert.issuer || '公网 CA') + '，到期 ' + until + '）。';
                }
            } catch (error) {
                if (note && deep) note.textContent = '读取端点状态失败：' + error.message;
            } finally {
                clearTimeout(timer);
            }
        }

        function renderCfTokens(tokens) {
            const box = document.getElementById('cfTokenOptions');
            if (!box) return;
            box.innerHTML = '';
            tokens.forEach(function (item) {
                const chip = document.createElement('button');
                chip.type = 'button';
                chip.className = 'tls-mode-btn' + (item.uuid === cfPicked ? ' active' : '');
                chip.setAttribute('data-action', 'pickCfToken');
                chip.setAttribute('data-args', JSON.stringify([item.uuid]));
                chip.textContent = (item.label || '令牌') + ' ·' + item.tail;
                chip.title = '点击选用这把令牌';
                box.appendChild(chip);
                const drop = document.createElement('button');
                drop.type = 'button';
                drop.className = 'tls-mode-btn';
                drop.setAttribute('data-action', 'removeCfToken');
                drop.setAttribute('data-args', JSON.stringify([item.uuid]));
                drop.textContent = '×';
                drop.title = '删除这把令牌';
                box.appendChild(drop);
            });
            if (!tokens.length) {
                const hint = document.createElement('span');
                hint.className = 'settings-help';
                hint.textContent = '还没有保存任何 Cloudflare 令牌。';
                box.appendChild(hint);
            }
        }

        async function toggleMarketProvider(uuid, subscribe, inviteCode) {
            const status = document.getElementById('marketStatus');
            if (status) status.textContent = subscribe ? ('正在订阅 ' + inviteCode + ' …') : '正在取消选择…';
            try {
                const response = await fetch(subscribe ? 'api/market-subscribe' : 'api/market-remove', {
                    method: 'POST',
                    credentials: 'same-origin',
                    headers: { 'Content-Type': 'application/x-www-form-urlencoded' },
                    body: new URLSearchParams({ uuid: uuid, csrf_token: axisnowCsrf() })
                });
                const data = await response.json();
                if (!response.ok || !data.ok) throw new Error(data.reason || data.error || '操作失败');
                if (status) {
                    status.textContent = subscribe
                        ? ('已订阅 ' + data.name + '，调度域 ' + (data.domains || []).join('，') + '。重新拉取订阅即可看到新分组。')
                        : '已从订阅中移除该提供商。';
                }
                loadMarket();
            } catch (error) {
                if (status) status.textContent = '操作失败：' + error.message;
            }
        }

        function copyUpdateCommand() {
            const text = 'sudo c';
            if (navigator.clipboard && navigator.clipboard.writeText) {
                navigator.clipboard.writeText(text).catch(function () {});
                return;
            }
            const textarea = document.createElement('textarea');
            textarea.value = text;
            document.body.appendChild(textarea);
            textarea.select();
            document.execCommand('copy');
            document.body.removeChild(textarea);
        }

        // 选项由服务端渲染进 HTML，这里只恢复上次选中的模板并记住变更
        function initTemplateSelects() {
            ['clashTemplate', 'loonTemplate'].forEach(function (id) {
                const select = document.getElementById(id);
                if (!select) return;
                try {
                    const saved = localStorage.getItem(id);
                    if (saved && Array.prototype.some.call(select.options, function (option) {
                        return option.value === saved;
                    })) select.value = saved;
                } catch (error) {}
                select.addEventListener('change', function () {
                    try { localStorage.setItem(id, select.value); } catch (error) {}
                });
            });
        }

        // 原生下拉的弹出面板无法跟随页面样式，脚本可用时换成同一套玻璃质感的面板
        function enhanceTemplatePickers() {
            document.documentElement.classList.add('js-pickers');
            ['clashTemplate', 'loonTemplate'].forEach(function (id) {
                const select = document.getElementById(id);
                if (!select || select.dataset.enhanced) return;
                select.dataset.enhanced = '1';
                const wrap = select.parentNode;

                const picker = document.createElement('div');
                picker.className = 'picker';
                const trigger = document.createElement('button');
                trigger.type = 'button';
                trigger.className = 'picker-trigger';
                trigger.setAttribute('aria-haspopup', 'listbox');
                trigger.setAttribute('aria-expanded', 'false');
                const panel = document.createElement('div');
                panel.className = 'picker-panel';
                panel.setAttribute('role', 'listbox');

                function sync() {
                    const index = select.selectedIndex;
                    const current = select.options[index];
                    trigger.textContent = current ? current.textContent : '';
                    trigger.title = trigger.textContent;
                    Array.prototype.forEach.call(panel.children, function (item, position) {
                        item.setAttribute('aria-selected', position === index ? 'true' : 'false');
                    });
                }

                function choose(index) {
                    select.selectedIndex = index;
                    try { select.dispatchEvent(new Event('change', { bubbles: true })); } catch (error) {}
                    sync();
                }

                function close() {
                    picker.classList.remove('open');
                    trigger.setAttribute('aria-expanded', 'false');
                }

                Array.prototype.forEach.call(select.options, function (option, index) {
                    const item = document.createElement('div');
                    item.className = 'picker-option';
                    item.setAttribute('role', 'option');
                    item.textContent = option.textContent;
                    item.addEventListener('click', function () {
                        choose(index);
                        close();
                        trigger.focus();
                    });
                    panel.appendChild(item);
                });

                trigger.addEventListener('click', function () {
                    const open = picker.classList.toggle('open');
                    trigger.setAttribute('aria-expanded', open ? 'true' : 'false');
                });
                trigger.addEventListener('keydown', function (event) {
                    if (event.key === 'Escape') { close(); return; }
                    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
                        event.preventDefault();
                        const next = select.selectedIndex + (event.key === 'ArrowDown' ? 1 : -1);
                        if (next >= 0 && next < select.options.length) choose(next);
                    }
                });
                document.addEventListener('click', function (event) {
                    if (!picker.contains(event.target)) close();
                });

                picker.appendChild(trigger);
                picker.appendChild(panel);
                wrap.appendChild(picker);
                sync();
            });
        }

        function syncObfuscateSwitch() {
            const meta = document.querySelector('meta[name="obfuscate-sub"]');
            let enabled = !meta || meta.content !== 'false';
            let stored = null;
            try { stored = localStorage.getItem('cfSubObfuscate'); } catch (error) {}
            if (stored === '1' || stored === '0') enabled = stored === '1';
            switches.switchObfuscate = enabled;
            const el = document.getElementById('switchObfuscate');
            if (el) el.classList.toggle('active', enabled);

            let converterOn = false;
            try { converterOn = localStorage.getItem('cfSubConverter') === '1'; } catch (error) {}
            switches.switchConverter = converterOn;
            const converterEl = document.getElementById('switchConverter');
            if (converterEl) converterEl.classList.toggle('active', converterOn);

            // 新版格式识别不了老程序，默认跟随服务端 CF_SUB_TEMPLATE_FORMAT
            const modernMeta = document.querySelector('meta[name="template-modern"]');
            let modern = !!(modernMeta && modernMeta.content === 'true');
            let modernStored = null;
            try { modernStored = localStorage.getItem('cfSubTplModern'); } catch (error) {}
            if (modernStored === '1' || modernStored === '0') modern = modernStored === '1';
            switches.switchTplModern = modern;
            const modernEl = document.getElementById('switchTplModern');
            if (modernEl) modernEl.classList.toggle('active', modern);

            const rsMeta = document.querySelector('meta[name="ruleset-inline"]');
            let rsInline = !!(rsMeta && rsMeta.content === 'true');
            let rsStored = null;
            try { rsStored = localStorage.getItem('cfSubRsInline'); } catch (error) {}
            if (rsStored === '1' || rsStored === '0') rsInline = rsStored === '1';
            switches.switchRsInline = rsInline;
            const rsEl = document.getElementById('switchRsInline');
            if (rsEl) rsEl.classList.toggle('active', rsInline);

            // 两个组开关默认开着，只恢复用户显式关过的状态
            let ipGroupOn = true;
            let marketOn = true;
            try {
                ipGroupOn = localStorage.getItem('cfSubIPSources') !== '0';
                marketOn = localStorage.getItem('cfSubMarket') !== '0';
            } catch (error) {}
            switches.switchIPSources = ipGroupOn;
            switches.switchMarket = marketOn;
            const ipGroupEl = document.getElementById('switchIPSources');
            if (ipGroupEl) ipGroupEl.classList.toggle('active', ipGroupOn);
            const marketEl = document.getElementById('switchMarket');
            if (marketEl) marketEl.classList.toggle('active', marketOn);
            applyIPGroupSwitch();
            applyMarketGroupSwitch();
            setupEndpointSync();
        }

        // 服务端已实现原生输出的客户端类型；不在表里的类型只有打开第三方转换才可用
        const NATIVE_TARGETS = {
            clash: 'clash', surge: 'surge', quanx: 'quanx', 'sing-box': 'sing-box', loon: 'loon'
        };

        function applyDefaultSources() {
            var ipMeta = document.querySelector('meta[name="default-ip-sources"]');
            var domainMeta = document.querySelector('meta[name="default-domain-sources"]');
            var ipSelected = new Set((ipMeta ? ipMeta.content : 'vvhan,hostmonit,bestproxy').split(',').map(function (item) { return item.trim(); }));
            var domainSelected = new Set((domainMeta ? domainMeta.content : 'default,community,official').split(',').map(function (item) { return item.trim(); }));
            document.querySelectorAll('[data-source]').forEach(function (button) {
                var key = button.getAttribute('data-source');
                var active = ipSelected.has(key);
                button.classList.toggle('active', active);
                var hidden = document.getElementById('ipSource' + key.charAt(0).toUpperCase() + key.slice(1));
                if (hidden) hidden.checked = active;
            });
            document.querySelectorAll('[data-domain-source]').forEach(function (button) {
                var key = button.getAttribute('data-domain-source');
                var active = domainSelected.has(key);
                button.classList.toggle('active', active);
                var hidden = document.getElementById('domainSource' + key.charAt(0).toUpperCase() + key.slice(1));
                if (hidden) hidden.checked = active;
            });
        }

        // 页面加载完成后初始化
        window.addEventListener('load', function () {
            renderSourceOptions();
            initTemplateSelects();
            enhanceTemplatePickers();
            applyDefaultSources();
            syncObfuscateSwitch();
            let savedPage = 'home';
            try { savedPage = localStorage.getItem('cfSubPage') || 'home'; } catch (error) {}
            showPage(savedPage, false);
            initBackground();
        });
        window.addEventListener('load', function() {
            // 初始化传输协议UI状态（XHTTP默认开启按钮active）
            const xhttpBtn = document.querySelector('[data-type="xhttp"]');
            // [优化] 冗余初始化已移除：HTML中按钮已自带active类，JS无需重复设置
            // xhttpBtn.classList.add('active');  // [已清理] 冗余代码
            const grpcBtn = document.querySelector('[data-type="grpc"]');
            // [优化] 冗余初始化已移除：HTML中按钮已自带active类
            // grpcBtn.classList.add('active');  // [已清理] 冗余代码
            // 初始化gRPC选项组可见性
            const grpcOpt = document.getElementById('grpcOptionsGroup');
            if (grpcOpt) grpcOpt.style.display = switches.switchGRPC ? 'block' : 'none';
            // 初始化gRPC TLS开关可见性（默认隐藏，选gRPC时显示）
            const grpcTlsContainerInit = document.getElementById('grpcTlsSwitchContainer');
            if (grpcTlsContainerInit) grpcTlsContainerInit.style.display = 'none';
            // 初始化TLS端口模式容器可见性（默认显示）
            const tlsPortContainerInit = document.getElementById('tlsPortModeContainer');
            if (tlsPortContainerInit) tlsPortContainerInit.style.display = 'block';
            updatePathLabel();
            updatePathVisibility();
            syncIPISPButtons();
            syncDomainSourcesButtons();
        });

        // =====  end background =====

        let switches = {
            switchDomain: true,
            switchIPSources: true,
            switchMarket: true,
            // switchIP 和 switchGitHub 已移除，改用 ipSources 多选按钮组
            switchVL: true,
            switchTJ: false,
            switchVM: false,
            // switchTLS: false,  // [已清理] 旧字段，实际未在任何地方引用，保留会混淆视听
            switchTLSEnc: true,  // 选择模式下的子开关：true=仅加密端口
            switchECH: false,
            switchXHTTP: true,
            switchWS: false,
            switchGRPC: false,
            switchObfuscate: true,
            switchConverter: false,
            switchTplModern: false,
            switchRsInline: false,
            // grpcPortMode 已移至 switches 外部作为字符串状态变量(见下方注释)
        };

        // gRPC TLS端口选择状态：'443'=仅443端口(TLS) / '80'=仅80端口 / 'both'=两者混合
        let grpcPortMode = '443';  // 默认443

        // 选择gRPC TLS端口模式（三按钮互斥：443 / 80 / 443+80）
        function selectGrpcPortMode(mode) {
            // 关闭所有gRPC端口按钮
            document.querySelectorAll('[data-grpc-port]').forEach(btn => {
                btn.classList.remove('active');
            });
            // 启用选中的gRPC端口按钮
            const selectedBtn = document.querySelector('[data-grpc-port="' + mode + '"]');
            if (selectedBtn) {
                selectedBtn.classList.add('active');
            }
            // 更新状态变量
            grpcPortMode = mode;
        }

        // IP版本选择卡片按键（IPv4/IPv6 多选）
        function toggleIPVersion(id) {
            const btn = document.querySelector('[data-ip="' + id + '"]');
            if (!btn) return;
            btn.classList.toggle('active');
            // 同步隐藏复选框状态
            const checkboxId = id + 'Enabled';
            const checkbox = document.getElementById(checkboxId);
            if (checkbox) {
                checkbox.checked = btn.classList.contains('active');
            }
        }

        // 运营商选择卡片按键（移动/联通/电信 多选）
        function toggleISP(key) {
            const map = { mobile: 'ispMobile', unicom: 'ispUnicom', telecom: 'ispTelecom' };
            const checkboxId = map[key];
            const btn = document.querySelector('[data-isp="' + key + '"]');
            if (!btn) return;
            btn.classList.toggle('active');
            // 同步隐藏复选框状态
            const checkbox = document.getElementById(checkboxId);
            if (checkbox) {
                checkbox.checked = btn.classList.contains('active');
            }
        }

        // 优选IP来源多选按钮（GitHub优选/VPS789三网/VPS789综合/反代IP池/默认优选域名 多选）
        function toggleIPSource(source) {
            const btn = document.querySelector('[data-source="' + source + '"]');
            if (!btn) return;
            btn.classList.toggle('active');
            const checkbox = document.getElementById(ipSourceInputId(source));
            if (checkbox) checkbox.checked = btn.classList.contains('active');
            const anyActive = Array.from(document.querySelectorAll('[data-source]')).some(function (item) {
                return item.classList.contains('active');
            });
            if (!anyActive) {
                btn.classList.add('active');
                if (checkbox) checkbox.checked = true;
            }
        }

        function setSourceActive(key, on) {
            const btn = document.querySelector('[data-source="' + key + '"]');
            if (!btn) return;
            btn.classList.toggle('active', on);
            const hidden = document.getElementById(ipSourceInputId(key));
            if (hidden) hidden.checked = on;
        }

        function activeIPSources() {
            return Array.from(document.querySelectorAll('[data-source]')).filter(function (btn) {
                return btn.classList.contains('active');
            }).map(function (btn) {
                return btn.getAttribute('data-source');
            });
        }

        function defaultIPSources() {
            const meta = document.querySelector('meta[name="default-ip-sources"]');
            return (meta ? meta.content : '').split(',').map(function (item) {
                return item.trim();
            }).filter(Boolean);
        }

        // 关组时把当前多选快照下来，重新打开原样恢复，免得用户再点一遍 22 个按钮
        function applyIPGroupSwitch() {
            const group = document.getElementById('ipSourceGroup');
            if (group) group.classList.toggle('group-disabled', !switches.switchIPSources);
            if (!switches.switchIPSources) {
                let saved = null;
                try { saved = JSON.parse(localStorage.getItem('cfSubIPSelection') || 'null'); } catch (error) {}
                if (!Array.isArray(saved) || !saved.length) {
                    try { localStorage.setItem('cfSubIPSelection', JSON.stringify(activeIPSources())); } catch (error) {}
                }
                activeIPSources().forEach(function (key) { setSourceActive(key, false); });
                return;
            }
            let restored = null;
            try { restored = JSON.parse(localStorage.getItem('cfSubIPSelection') || 'null'); } catch (error) {}
            const keys = Array.isArray(restored) && restored.length ? restored : defaultIPSources();
            keys.forEach(function (key) { setSourceActive(key, true); });
        }

        function applyMarketGroupSwitch() {
            const group = document.getElementById('marketGroup');
            if (group) group.classList.toggle('group-disabled', !switches.switchMarket);
        }

        function getSelectedIPSources() {
            if (!switches.switchIPSources) return [];
            return activeIPSources();
        }

        // [新增] 同步IP版本和运营商选择的UI按钮状态（从URL参数或默认值同步到按钮视觉状态）
        function syncIPISPButtons() {
            // 读取URL参数（如果有的话），否则使用默认值（全选）
            const urlParams = new URLSearchParams(window.location.search);

            // IP版本选择：默认全选，URL参数可覆盖
            const ipv4Checked = urlParams.get('ipv4') !== 'no';
            const ipv6Checked = urlParams.get('ipv6') !== 'no';

            // 同步IPv4按钮
            const ipv4Btn = document.querySelector('[data-ip="ipv4"]');
            if (ipv4Btn) {
                if (ipv4Checked) {
                    ipv4Btn.classList.add('active');
                } else {
                    ipv4Btn.classList.remove('active');
                }
            }
            // 同步IPv6按钮
            const ipv6Btn = document.querySelector('[data-ip="ipv6"]');
            if (ipv6Btn) {
                if (ipv6Checked) {
                    ipv6Btn.classList.add('active');
                } else {
                    ipv6Btn.classList.remove('active');
                }
            }
            // 同步隐藏复选框状态
            const ipv4Checkbox = document.getElementById('ipv4Enabled');
            if (ipv4Checkbox) ipv4Checkbox.checked = ipv4Checked;
            const ipv6Checkbox = document.getElementById('ipv6Enabled');
            if (ipv6Checkbox) ipv6Checkbox.checked = ipv6Checked;

            // 运营商选择：默认全选，URL参数可覆盖
            const ispMobileChecked = urlParams.get('ispMobile') !== 'no';
            const ispUnicomChecked = urlParams.get('ispUnicom') !== 'no';
            const ispTelecomChecked = urlParams.get('ispTelecom') !== 'no';

            // 同步移动按钮
            const mobileBtn = document.querySelector('[data-isp="mobile"]');
            if (mobileBtn) {
                if (ispMobileChecked) {
                    mobileBtn.classList.add('active');
                } else {
                    mobileBtn.classList.remove('active');
                }
            }
            // 同步联通按钮
            const unicomBtn = document.querySelector('[data-isp="unicom"]');
            if (unicomBtn) {
                if (ispUnicomChecked) {
                    unicomBtn.classList.add('active');
                } else {
                    unicomBtn.classList.remove('active');
                }
            }
            // 同步电信按钮
            const telecomBtn = document.querySelector('[data-isp="telecom"]');
            if (telecomBtn) {
                if (ispTelecomChecked) {
                    telecomBtn.classList.add('active');
                } else {
                    telecomBtn.classList.remove('active');
                }
            }
            // 同步隐藏复选框状态
            const ispMobileCheckbox = document.getElementById('ispMobile');
            if (ispMobileCheckbox) ispMobileCheckbox.checked = ispMobileChecked;
            const ispUnicomCheckbox = document.getElementById('ispUnicom');
            if (ispUnicomCheckbox) ispUnicomCheckbox.checked = ispUnicomChecked;
            const ispTelecomCheckbox = document.getElementById('ispTelecom');
            if (ispTelecomCheckbox) ispTelecomCheckbox.checked = ispTelecomChecked;

            // 同步优选IP来源按钮状态
            syncIPSourcesButtons();
        }

        // 同步优选IP来源按钮UI状态（从URL参数或默认值同步）
        function syncIPSourcesButtons() {
            const urlParams = new URLSearchParams(window.location.search);
            const ipSourcesParam = urlParams.get('ipSources');
            const ipMeta = document.querySelector('meta[name="default-ip-sources"]');
            let selectedSources = (ipMeta ? ipMeta.content : 'vvhan,hostmonit,bestproxy').split(',').map(s => s.trim());
            if (ipSourcesParam) {
                selectedSources = ipSourcesParam.split(',').map(s => s.trim());
            }
            document.querySelectorAll('[data-source]').forEach(function (btn) {
                const source = btn.getAttribute('data-source');
                const checkbox = document.getElementById(ipSourceInputId(source));
                const isActive = selectedSources.includes(source);
                btn.classList.toggle('active', isActive);
                if (checkbox) checkbox.checked = isActive;
            });
        }

        // ===== 优选域名来源（默认优选域名 / 社区维护优选 / 大型站点域名）=====
        const DOMAIN_SOURCE_KEYS = ['default', 'community', 'official'];
        const DOMAIN_SOURCE_INPUT_MAP = {
            'default': 'domainSourceDefault',
            'community': 'domainSourceCommunity',
            'official': 'domainSourceOfficial'
        };

        // 获取当前选中的优选域名来源
        function getSelectedDomainSources() {
            const sources = [];
            for (const key of DOMAIN_SOURCE_KEYS) {
                const el = document.getElementById(DOMAIN_SOURCE_INPUT_MAP[key]);
                if (el && el.checked) sources.push(key);
            }
            return sources;
        }

        // 优选域名来源多选（至少保留一个选中）
        function toggleDomainSource(source) {
            const btn = document.querySelector('[data-domain-source="' + source + '"]');
            if (!btn) return;
            btn.classList.toggle('active');
            const checkbox = document.getElementById(DOMAIN_SOURCE_INPUT_MAP[source]);
            if (checkbox) checkbox.checked = btn.classList.contains('active');

            const anyActive = DOMAIN_SOURCE_KEYS.some(key => {
                const b = document.querySelector('[data-domain-source="' + key + '"]');
                return b && b.classList.contains('active');
            });
            if (!anyActive) {
                btn.classList.add('active');
                if (checkbox) checkbox.checked = true;
            }
            estimateNodeCount();
        }

        // 同步优选域名来源按钮UI状态（从URL参数或默认值同步）
        function syncDomainSourcesButtons() {
            const urlParams = new URLSearchParams(window.location.search);
            const param = urlParams.get('domainSources');
            const domainMeta = document.querySelector('meta[name="default-domain-sources"]');
            let selected = (domainMeta ? domainMeta.content : 'default,community,official').split(',').map(s => s.trim()).filter(Boolean);
            if (!selected.length) selected = DOMAIN_SOURCE_KEYS.slice();
            if (param) {
                const parsed = param.split(',').map(s => s.trim()).filter(Boolean);
                if (parsed.length) selected = parsed;
            }
            for (const key of DOMAIN_SOURCE_KEYS) {
                const btn = document.querySelector('[data-domain-source="' + key + '"]');
                const checkbox = document.getElementById(DOMAIN_SOURCE_INPUT_MAP[key]);
                const isActive = selected.includes(key);
                if (btn) btn.classList.toggle('active', isActive);
                if (checkbox) checkbox.checked = isActive;
            }
        }

        // 协议三选一互斥（VLESS / Trojan / VMess）- 按钮样式
        function selectProto(proto) {
            // 关闭所有协议按钮
            document.querySelectorAll('[data-proto]').forEach(btn => {
                btn.classList.remove('active');
            });

            // 启用选中的协议按钮
            const selectedBtn = document.querySelector('[data-proto="' + proto + '"]');
            if (selectedBtn) {
                selectedBtn.classList.add('active');
            }

            // 同步 switches 状态
            switches.switchVL = (proto === 'vl');
            switches.switchTJ = (proto === 'tj');
            switches.switchVM = (proto === 'vm');
        }

        // 传输协议三选一互斥（XHTTP / WS / gRPC）- 按钮样式
        function selectTransport(type) {
            // 关闭所有传输模式按钮
            document.querySelectorAll('[data-type]').forEach(btn => {
                btn.classList.remove('active');
            });

            // 启用选中的传输模式按钮
            const selectedBtn = document.querySelector('[data-type="' + type + '"]');
            if (selectedBtn) {
                selectedBtn.classList.add('active');
            }

            // 同步 switches 状态
            switches.switchXHTTP = (type === 'xhttp');
            switches.switchWS = (type === 'ws');
            switches.switchGRPC = (type === 'grpc');

            // 显示/隐藏 gRPC 选项组
            const grpcOpt = document.getElementById('grpcOptionsGroup');

            if (type === 'xhttp') {
                // XHTTP模式下，隐藏gRPC选项
                if (grpcOpt) grpcOpt.style.display = 'none';
                // 非gRPC模式下：显示TLS端口模式（恢复标准控制）
                const tlsPortContainer = document.getElementById('tlsPortModeContainer');
                if (tlsPortContainer) tlsPortContainer.style.display = 'block';
                // 隐藏gRPC TLS独立开关（不在gRPC模式下显示）
                const grpcTlsContainer = document.getElementById('grpcTlsSwitchContainer');
                if (grpcTlsContainer) grpcTlsContainer.style.display = 'none';
                updatePathVisibility();  // updatePathVisibility 内部已调用 updatePathLabel，此处无需重复
            } else if (type === 'ws') {
                // WebSocket模式下，隐藏gRPC选项
                if (grpcOpt) grpcOpt.style.display = 'none';
                // 非gRPC模式下：显示TLS端口模式（恢复标准控制）
                const tlsPortContainer = document.getElementById('tlsPortModeContainer');
                if (tlsPortContainer) tlsPortContainer.style.display = 'block';
                // 隐藏gRPC TLS独立开关
                const grpcTlsContainer = document.getElementById('grpcTlsSwitchContainer');
                if (grpcTlsContainer) grpcTlsContainer.style.display = 'none';
                updatePathVisibility();  // updatePathVisibility 内部已调用 updatePathLabel，此处无需重复
            } else if (type === 'grpc') {
                // gRPC模式下，显示gRPC选项组
                if (grpcOpt) grpcOpt.style.display = 'block';
                // gRPC模式下：隐藏TLS端口模式三个按钮（由gRPC TLS独立开关替代）
                const tlsPortContainer = document.getElementById('tlsPortModeContainer');
                if (tlsPortContainer) tlsPortContainer.style.display = 'none';
                // 显示gRPC TLS独立开关
                const grpcTlsContainer = document.getElementById('grpcTlsSwitchContainer');
                if (grpcTlsContainer) grpcTlsContainer.style.display = 'block';
                updatePathVisibility();
            }
        }

        function toggleSwitch(id) {
            const switchEl = document.getElementById(id);
            switches[id] = !switches[id];
            switchEl.classList.toggle('active');
            if (id === 'switchObfuscate') {
                try { localStorage.setItem('cfSubObfuscate', switches.switchObfuscate ? '1' : '0'); } catch (error) {}
            }
            if (id === 'switchConverter') {
                try { localStorage.setItem('cfSubConverter', switches.switchConverter ? '1' : '0'); } catch (error) {}
            }
            if (id === 'switchTplModern') {
                try { localStorage.setItem('cfSubTplModern', switches.switchTplModern ? '1' : '0'); } catch (error) {}
            }
            if (id === 'switchRsInline') {
                try { localStorage.setItem('cfSubRsInline', switches.switchRsInline ? '1' : '0'); } catch (error) {}
            }
            if (id === 'switchIPSources') {
                try { localStorage.setItem('cfSubIPSources', switches.switchIPSources ? '1' : '0'); } catch (error) {}
                applyIPGroupSwitch();
                estimateNodeCount();
            }
            if (id === 'switchMarket') {
                try { localStorage.setItem('cfSubMarket', switches.switchMarket ? '1' : '0'); } catch (error) {}
                applyMarketGroupSwitch();
                estimateNodeCount();
            }
            if (id === 'switchDomain') {
                const domainSrcGroup = document.getElementById('domainSourceGroup');
                if (domainSrcGroup) domainSrcGroup.style.display = switches.switchDomain ? 'block' : 'none';
                estimateNodeCount();
            }
            if (id === 'switchECH') {
                const echOpt = document.getElementById('echOptionsGroup');
                if (echOpt) echOpt.style.display = switches.switchECH ? 'block' : 'none';
                // ECH开启时：自动选择标准模式并设为仅加密端口(443)
                if (switches.switchECH) {
                    // 选中标准模式绿色小按钮
                    document.querySelectorAll('.tls-mode-btn[data-mode]').forEach(btn => {
                        btn.classList.remove('active');
                    });
                    const stdBtn = document.querySelector('.tls-mode-btn[data-mode="std"]');
                    if (stdBtn) stdBtn.classList.add('active');
                    switches.switchTLSEnc = true;
                    const encEl = document.getElementById('switchTLSEnc');
                    if (encEl) encEl.classList.add('active');
                    updateTLSPanel();
                }
            }
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
            if (id === 'switchGRPC') {
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                // gRPC按钮样式：切换active状态
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                const grpcBtn = document.querySelector('[data-type="grpc"]');
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                if (grpcBtn) {
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                    switches.switchGRPC = grpcBtn.classList.contains('active');
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                }
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                const grpcOpt = document.getElementById('grpcOptionsGroup');
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                if (grpcOpt) grpcOpt.style.display = switches.switchGRPC ? 'block' : 'none';
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                // gRPC开启时隐藏路径输入框，关闭时根据XHTTP状态恢复
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
                updatePathVisibility();
            // [已清理] 死代码：HTML中不存在id为switchGRPC的元素，传输模式由selectTransport按钮控制
            }
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
            if (id === 'switchXHTTP') {
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
                // XHTTP按钮样式：切换active状态
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
                const xhttpBtn = document.querySelector('[data-type="xhttp"]');
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
                if (xhttpBtn) {
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
                    switches.switchXHTTP = xhttpBtn.classList.contains('active');
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
                }
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
                updatePathLabel();
            // [已清理] 死代码：HTML中不存在id为switchXHTTP的元素，传输模式由selectTransport按钮控制
            }

            // TLS端口模式变化处理
            if (id === 'switchTLSEnc') {
                updateTLSPanel();
            }
        }

        // 订阅转换地址（从服务器注入）
        const SUB_CONVERTER_URL = document.querySelector('meta[name="converter-url"]').content;

        // 获取当前选中的传输模式
        function getCurrentTransport() {
            const activeBtn = document.querySelector('[data-type].active');
            return activeBtn ? activeBtn.getAttribute('data-type') : 'xhttp';
        }

        // 更新路径输入框标签（根据传输模式动态切换XHTTP/WebSocket）
        function updatePathLabel() {
            const label = document.getElementById('pathLabel');
            const desc = document.getElementById('pathDesc');
            const grp = document.getElementById('pathFormGroup');
            if (!label) return;
            const transport = getCurrentTransport();
            // gRPC模式下隐藏路径输入框
            if (transport === 'grpc') {
                if (grp) grp.style.display = 'none';
                return;
            }
            if (transport === 'xhttp') {
                // XHTTP模式 → 显示XHTTP路径
                label.textContent = 'XHTTP路径';
                if (desc) desc.textContent = '自定义XHTTP路径，例如：/xhttp 或 /';
                if (grp) grp.style.display = 'block';
            } else {
                // WebSocket模式 → 显示WebSocket路径
                label.textContent = 'WebSocket路径（可选）';
                if (desc) desc.textContent = '自定义WebSocket路径，例如：/v2ray 或 /';
                if (grp) grp.style.display = 'block';
            }
        }

        // 更新路径输入框可见性（gRPC模式下隐藏，其他模式显示）
        function updatePathVisibility() {
            const transport = getCurrentTransport();
            const grp = document.getElementById('pathFormGroup');
            if (grp) {
                grp.style.display = transport === 'grpc' ? 'none' : 'block';
            }
            updatePathLabel();
        }

                // [已清理] 空函数占位符，无实际逻辑，保留以备后续扩展
                // 原空函数体已移除

        // 更新TLS端口模式子面板显示（标准/选择模式显示子开关，全端口模式隐藏）
        function updateTLSPanel() {
            const selectedMode = getTLSMode();
            const panel = document.getElementById('tlsEncPanel');
            const label = document.getElementById('tlsEncLabel');
            const desc = document.getElementById('tlsEncDesc');
            if (!panel) return;
            if (selectedMode === 'all') {
                panel.style.display = 'none';
            } else {
                panel.style.display = 'block';
                if (selectedMode === 'std') {
                    if (label) label.textContent = '启用 TLS（标准）';
                    if (desc) desc.textContent = '关闭：仅走 80 端口（非加密）；打开：仅走 443 端口（加密）';
                } else {
                    if (label) label.textContent = '仅加密端口';
                    if (desc) desc.textContent = '打开：仅加密端口(443/2053/2083/2087/2096/8443)；关闭：仅非加密端口(80/8080/8880/2052/2082/2086/2095)';
                }
            }
        }

        // TLS端口模式切换（点击绿色小按钮）
        function selectTLSMode(mode) {
            // 移除所有按钮的 active 类
            document.querySelectorAll('.tls-mode-btn[data-mode]').forEach(btn => {
                btn.classList.remove('active');
            });
            // 给选中的按钮添加 active 类
            document.querySelector('.tls-mode-btn[data-mode="' + mode + '"]').classList.add('active');
            updateTLSPanel();
        }

        // 页面加载后初始化一次（脚本位于内容之后，DOM 已就绪）
        try { updateTLSPanel(); } catch (e) {}

        // 获取当前TLS端口模式设置
        function getTLSMode() {
            // 仅命中 TLS端口模式 的三个按钮（带 data-mode），避免误取协议/传输/IP/运营商按钮的 active 类
            const activeBtn = document.querySelector('.tls-mode-btn[data-mode].active');
            return activeBtn ? activeBtn.getAttribute('data-mode') : 'std';
        }

        // 获取TLS加密端口选择
        function getTLSEncOnly() {
            return switches.switchTLSEnc !== false;  // 默认true
        }

        function tryOpenApp(schemeUrl, fallbackCallback, timeout) {
            timeout = timeout || 2500;
            let appOpened = false;
            let callbackExecuted = false;
            const startTime = Date.now();

            const blurHandler = () => {
                const elapsed = Date.now() - startTime;
                if (elapsed < 3000 && !callbackExecuted) {
                    appOpened = true;
                }
            };

            window.addEventListener('blur', blurHandler);

            const hiddenHandler = () => {
                const elapsed = Date.now() - startTime;
                if (elapsed < 3000 && !callbackExecuted) {
                    appOpened = true;
                }
            };

            document.addEventListener('visibilitychange', hiddenHandler);

            const iframe = document.createElement('iframe');
            iframe.style.display = 'none';
            iframe.style.width = '1px';
            iframe.style.height = '1px';
            iframe.src = schemeUrl;
            document.body.appendChild(iframe);

            setTimeout(() => {
                if (iframe.parentNode) iframe.parentNode.removeChild(iframe);
                window.removeEventListener('blur', blurHandler);
                document.removeEventListener('visibilitychange', hiddenHandler);

                if (!callbackExecuted) {
                    callbackExecuted = true;
                    if (!appOpened && fallbackCallback) {
                        fallbackCallback();
                    }
                }
            }, timeout);
        }

        // ====== 节点数量预览功能 ======
        function estimateNodeCount() {
            // 获取当前配置
            const ipv4Enabled = document.getElementById('ipv4Enabled').checked;
            const ipv6Enabled = document.getElementById('ipv6Enabled').checked;
            const ispMobile = document.getElementById('ispMobile').checked;
            const ispUnicom = document.getElementById('ispUnicom').checked;
            const ispTelecom = document.getElementById('ispTelecom').checked;
            const hasVl = switches.switchVL;
            const hasTj = switches.switchTJ;
            const hasVm = switches.switchVM;
            const hasXhttp = switches.switchXHTTP;
            const hasWs = switches.switchWS;
            const hasGrpc = switches.switchGRPC;
            const tlsMode = getTLSMode();
            const hasEch = switches.switchECH;

            // 计算协议数量
            const protoCount = (hasVl ? 1 : 0) + (hasTj ? 1 : 0) + (hasVm ? 1 : 0);
            if (protoCount === 0) return 0;

            // 计算传输协议数量
            let transportCount = 0;
            if (hasXhttp) transportCount++;
            if (hasWs) transportCount++;
            if (hasGrpc) transportCount++;
            if (transportCount === 0) return 0;

            // 计算端口数量（基于TLS模式）
            let portCount = 0;
            if (tlsMode === 'std') {
                portCount = 1; // 标准模式：1个端口
            } else if (tlsMode === 'all') {
                portCount = 13; // 全端口模式：6个HTTPS + 7个HTTP
            } else if (tlsMode === 'sel') {
                portCount = 6; // 选择模式：6个加密端口 或 7个非加密端口
            }
            if (portCount === 0) portCount = 1;

            // 估算IP数量
            let estimatedIps = 0;
            // 优选域名：按选中的域名来源分组去重估算
            if (switches.switchDomain) {
                const domainSources = getSelectedDomainSources();
                const hasDefault = domainSources.includes('default');
                const hasCommunity = domainSources.includes('community');
                const hasOfficial = domainSources.includes('official');
                let domainCount = 0;
                if (hasCommunity) domainCount = 10;      // 社区组已包含默认组全部域名
                else if (hasDefault) domainCount = 7;    // 仅默认组
                if (hasOfficial) domainCount += 10;      // 大型站点组
                estimatedIps += domainCount;
            }
            const ipSources = getSelectedIPSources();
            const SOURCE_IP_ESTIMATE = {
                default: 3, vvhan: 15, hostmonit: 20, bestproxy: 110, dynamic: 0,
                wetest: 17, uouin: 40, xinyitang3: 18, tiancheng: 72, s5gy: 109,
                gslege: 4, junzhen: 12, svip: 15, loveztm: 3, ymyuuu: 10,
                yuanxiawan: 15, cmliu: 34, joname1: 99, jiechaocc: 6, ahang39: 10
            };
            ipSources.forEach(function (key) {
                estimatedIps += SOURCE_IP_ESTIMATE[key] || 0;
            });
            if (ipSources.includes('dynamic') && (ipv4Enabled || ipv6Enabled)) {
                estimatedIps += ((ispMobile ? 1 : 0) + (ispUnicom ? 1 : 0) + (ispTelecom ? 1 : 0)) * 10
                    + (ipv6Enabled ? 10 : 0);
            }

            // gRPC模式下，传输协议只算1个（替换WS）
            let effectiveTransport = transportCount;
            if (hasGrpc) {
                effectiveTransport = 1; // gRPC替换所有WS链接
            }

            // 计算总节点数
            let totalCount = estimatedIps * protoCount * effectiveTransport * portCount;

            // 显示预览
            const preview = document.getElementById('nodeCountPreview');
            if (preview) {
                preview.style.display = 'block';
                let text = '预计生成节点数：约 ' + totalCount + ' 个（基于当前配置估算，实际数量可能因IP源返回结果而有所不同）';
                if (totalCount > 400) {
                    text += '；节点偏多，部分订阅转换后端会超时或拒绝，建议减少 IP 源或改用标准端口模式';
                }
                preview.textContent = text;
            }

            return totalCount;
        }

        // 监听相关开关变化，实时更新节点数预览
        function setupNodeCountListeners() {
            const ids = ['ipv4Enabled', 'ipv6Enabled', 'ispMobile', 'ispUnicom', 'ispTelecom',
                        'switchDomain', 'switchVL', 'switchTJ', 'switchVM',
                        'switchXHTTP', 'switchWS', 'switchGRPC', 'switchECH',
                        'ipSourceDefault', 'ipSourceVvhan', 'ipSourceHostmonit', 'ipSourceBestproxy', 'ipSourceDynamic',
                        'domainSourceDefault', 'domainSourceCommunity', 'domainSourceOfficial'];
            ids.forEach(id => {
                const el = document.getElementById(id);
                if (el) {
                    el.addEventListener('change', estimateNodeCount);
                    el.addEventListener('input', estimateNodeCount);
                }
            });
            // 传输模式切换
            document.querySelectorAll('[data-type]').forEach(btn => {
                btn.addEventListener('click', () => setTimeout(estimateNodeCount, 100));
            });
            // TLS模式切换
            document.querySelectorAll('[data-mode]').forEach(btn => {
                btn.addEventListener('click', () => setTimeout(estimateNodeCount, 100));
            });
        }

        function toBase64Url(text) {
            // 查询串的值都已 encodeURIComponent，正常只会是 ASCII；非 ASCII 时才走 UTF-8 编码
            const binary = /^[\x00-\xFF]*$/.test(text)
                ? text
                : Array.from(new TextEncoder().encode(text), (byte) => String.fromCharCode(byte)).join('');
            return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
        }

        function obfuscateSubscriptionUrl(url) {
            const index = url.indexOf('?');
            if (index === -1) return url;
            return url.slice(0, index + 1) + 's=' + toBase64Url(url.slice(index + 1));
        }

        function generateClientLink(clientType, clientName) {
            const domain = document.getElementById('domain').value.trim();
            const uuid = document.getElementById('uuid').value.trim();
            const customPath = document.getElementById('customPath').value.trim() || '/';

            if (!domain || !uuid) {
                alert('请先填写域名和UUID/Password');
                return;
            }

            // 检查至少选择一个协议
            if (!switches.switchVL && !switches.switchTJ && !switches.switchVM) {
                alert('请至少选择一个协议（VLESS、Trojan或VMess）');
                return;
            }

            // 检查至少选择一个传输协议
            if (!switches.switchXHTTP && !switches.switchWS && !switches.switchGRPC) {
                alert('请至少选择一个传输协议（XHTTP、WS或gRPC）');
                return;
            }

            // 更新节点数量预览
            estimateNodeCount();

            const ipv4Enabled = document.getElementById('ipv4Enabled').checked;
            const ipv6Enabled = document.getElementById('ipv6Enabled').checked;
            const ispMobile = document.getElementById('ispMobile').checked;
            const ispUnicom = document.getElementById('ispUnicom').checked;
            const ispTelecom = document.getElementById('ispTelecom').checked;

            // 获取选中的IP来源
            const selectedSources = getSelectedIPSources();
            // 整组关掉时不能留空：空值会被服务端当成"没传参数"而回落到默认来源
            const ipSourcesParam = selectedSources.length ? selectedSources.join(',') : 'none';

            // 获取选中的优选域名来源
            const domainSourcesParam = getSelectedDomainSources().join(',');

            const currentUrl = new URL(window.location.href);
            const baseUrl = currentUrl.origin;
            const basePath = (document.querySelector('meta[name="base-path"]').content || '').replace(/\/$/, '');
            let subscriptionUrl = `${baseUrl}${basePath}/${encodeURIComponent(uuid)}/sub?domain=${encodeURIComponent(domain)}&epd=${switches.switchDomain ? 'yes' : 'no'}&ipSources=${encodeURIComponent(ipSourcesParam)}&domainSources=${encodeURIComponent(domainSourcesParam)}`;
            // 服务端开着强制附带时，只有链接里显式说了不要才拦得住
            if (!selectedSources.includes('axisnow')) subscriptionUrl += '&axisnow=no';
            // 提供商线路由边缘市场开关独立控制
            subscriptionUrl += switches.switchMarket ? '&market=yes' : '&market=no';

            // 添加协议选择
            if (switches.switchVL) subscriptionUrl += '&ev=yes';
            if (switches.switchTJ) subscriptionUrl += '&et=yes';
            if (switches.switchVM) subscriptionUrl += '&mess=yes';

            if (!ipv4Enabled) subscriptionUrl += '&ipv4=no';
            if (!ipv6Enabled) subscriptionUrl += '&ipv6=no';
            if (!ispMobile) subscriptionUrl += '&ispMobile=no';
            if (!ispUnicom) subscriptionUrl += '&ispUnicom=no';
            if (!ispTelecom) subscriptionUrl += '&ispTelecom=no';

            // 添加TLS端口模式参数
            const tlsMode = getTLSMode();
            subscriptionUrl += '&tlsMode=' + encodeURIComponent(tlsMode);
            if (tlsMode === 'sel' || tlsMode === 'std') {
                subscriptionUrl += '&tlsEnc=' + (getTLSEncOnly() ? 'yes' : 'no');
            }
            if (switches.switchXHTTP) subscriptionUrl += '&ex=yes';
            if (switches.switchWS) subscriptionUrl += '&ws=yes';
            if (switches.switchGRPC) subscriptionUrl += '&eg=yes';
            const grpcSvcVal = document.getElementById('grpcServiceName') && document.getElementById('grpcServiceName').value.trim();
            if (grpcSvcVal) subscriptionUrl += '&grpcServiceName=' + encodeURIComponent(grpcSvcVal);
            const grpcModeVal = document.getElementById('grpcMode') && document.getElementById('grpcMode').value.trim();
            if (grpcModeVal) subscriptionUrl += '&grpcMode=' + encodeURIComponent(grpcModeVal);
            // gRPC TLS端口选择参数：443/80/both
            subscriptionUrl += '&grpcPortMode=' + encodeURIComponent(grpcPortMode);
            if (switches.switchECH) {
                subscriptionUrl += '&ech=yes';
                const dnsVal = document.getElementById('customDNS') && document.getElementById('customDNS').value.trim();
                if (dnsVal) subscriptionUrl += `&customDNS=${encodeURIComponent(dnsVal)}`;
                const domainVal = document.getElementById('customECHDomain') && document.getElementById('customECHDomain').value.trim();
                if (domainVal) subscriptionUrl += `&customECHDomain=${encodeURIComponent(domainVal)}`;
            }

            // 添加自定义路径
            if (customPath && customPath !== '/') {
                subscriptionUrl += `&path=${encodeURIComponent(customPath)}`;
            }

            let finalUrl = subscriptionUrl;
            let schemeUrl = '';
            let displayName = clientName || '';

            if (clientType === 'v2ray') {
                finalUrl = subscriptionUrl;
                const urlElement = document.getElementById('clientSubscriptionUrl');
                urlElement.textContent = finalUrl;
                urlElement.style.display = 'block';

                // 显示二维码和复制按钮
                showQrCodeAndButton(finalUrl);

                if (clientName === 'V2RAY') {
                    navigator.clipboard.writeText(finalUrl).then(() => {
                        alert(displayName + ' 订阅链接已复制');
                    });
                } else if (clientName === 'Shadowrocket') {
                    schemeUrl = 'shadowrocket://add/' + encodeURIComponent(finalUrl);
                    tryOpenApp(schemeUrl, () => {
                        navigator.clipboard.writeText(finalUrl).then(() => {
                            alert(displayName + ' 订阅链接已复制');
                        });
                    });
                } else if (clientName === 'V2RAYNG') {
                    schemeUrl = 'v2rayng://install?url=' + encodeURIComponent(finalUrl);
                    tryOpenApp(schemeUrl, () => {
                        navigator.clipboard.writeText(finalUrl).then(() => {
                            alert(displayName + ' 订阅链接已复制');
                        });
                    });
                } else if (clientName === 'NEKORAY') {
                    schemeUrl = 'nekoray://install-config?url=' + encodeURIComponent(finalUrl);
                    tryOpenApp(schemeUrl, () => {
                        navigator.clipboard.writeText(finalUrl).then(() => {
                            alert(displayName + ' 订阅链接已复制');
                        });
                    });
                }
            } else {
                const tplEl = clientType === 'clash'
                    ? document.getElementById('clashTemplate')
                    : (clientType === 'loon' ? document.getElementById('loonTemplate') : null);
                const chosenTemplate = tplEl ? tplEl.value : '';
                if (chosenTemplate && NATIVE_TARGETS[clientType]) {
                    // 选了模板就必须带模板配置：第三方转换器拿不到本服务的模板，模板优先走原生输出
                    finalUrl = subscriptionUrl + '&target=' + NATIVE_TARGETS[clientType]
                        + '&tpl=' + encodeURIComponent(chosenTemplate)
                        + '&fmt=' + (switches.switchTplModern ? 'new' : 'old')
                        + '&rs=' + (switches.switchRsInline ? 'inline' : 'none');
                } else if (switches.switchConverter) {
                // 显式打开第三方时才走转换后端，此时才需要混淆参数
                const customConvertUrl = document.getElementById('customConvertUrl')?.value.trim();
                const converterUrl = customConvertUrl || SUB_CONVERTER_URL;
                if (!/^https?:\/\//i.test(converterUrl)) {
                    alert('订阅转换地址必须以 http:// 或 https:// 开头');
                    return;
                }
                let converter;
                try {
                    converter = new URL(converterUrl);
                } catch (error) {
                    alert('订阅转换地址无效');
                    return;
                }
                converter.searchParams.set('target', clientType);
                converter.searchParams.set('url', switches.switchObfuscate
                    ? obfuscateSubscriptionUrl(subscriptionUrl)
                    : subscriptionUrl);
                converter.searchParams.set('insert', 'false');
                converter.searchParams.set('emoji', 'true');
                converter.searchParams.set('list', 'false');
                converter.searchParams.set('xudp', 'false');
                converter.searchParams.set('udp', 'false');
                converter.searchParams.set('tfo', 'false');
                converter.searchParams.set('expand', 'true');
                converter.searchParams.set('scv', 'false');
                converter.searchParams.set('fdn', 'false');
                converter.searchParams.set('new_name', 'true');
                finalUrl = converter.toString();
                } else if (NATIVE_TARGETS[clientType]) {
                    finalUrl = subscriptionUrl + '&target=' + NATIVE_TARGETS[clientType];
                } else {
                alert(displayName + ' 暂无本服务原生输出格式；如需使用请在设置里打开「使用第三方订阅转换后端」');
                return;
            }

                const urlElement = document.getElementById('clientSubscriptionUrl');
                urlElement.textContent = finalUrl;
                urlElement.style.display = 'block';

                // 显示二维码和复制按钮
                showQrCodeAndButton(finalUrl);

                if (clientType === 'clash') {
                    if (clientName === 'STASH') {
                        schemeUrl = 'stash://install?url=' + encodeURIComponent(finalUrl);
                        displayName = 'STASH';
                    } else {
                        schemeUrl = 'clash://install-config?url=' + encodeURIComponent(finalUrl);
                        displayName = 'CLASH';
                    }
                } else if (clientType === 'surge') {
                    schemeUrl = 'surge:///install-config?url=' + encodeURIComponent(finalUrl);
                    displayName = 'SURGE';
                } else if (clientType === 'sing-box') {
                    schemeUrl = 'sing-box://install-config?url=' + encodeURIComponent(finalUrl);
                    displayName = 'SING-BOX';
                } else if (clientType === 'loon') {
                    schemeUrl = 'loon://install?url=' + encodeURIComponent(finalUrl);
                    displayName = 'LOON';
                } else if (clientType === 'quanx') {
                    schemeUrl = 'quantumult-x://install-config?url=' + encodeURIComponent(finalUrl);
                    displayName = 'QUANTUMULT X';
                }

                if (schemeUrl) {
                    tryOpenApp(schemeUrl, () => {
                        navigator.clipboard.writeText(finalUrl).then(() => {
                            alert(displayName + ' 订阅链接已复制');
                        });
                    });
                } else {
                    navigator.clipboard.writeText(finalUrl).then(() => {
                        alert(displayName + ' 订阅链接已复制');
                    });
                }
            }
        }
    // ====== 二维码显示和复制链接功能 ======
    function showQrCodeAndButton(url) {
        scheduleLinkCheck(url);
        // 显示二维码容器
        const qrContainer = document.getElementById('qrCodeContainer');
        const qrDiv = document.getElementById('qrCode');
        const copyBtn = document.getElementById('copyUrlBtn');

        if (qrContainer) qrContainer.style.display = 'block';
        if (copyBtn) copyBtn.style.display = 'block';

        // 清除旧的二维码
        if (qrDiv) {
            qrDiv.innerHTML = '';
            // 使用QRCode.js生成二维码
            try {
                new QRCode(qrDiv, {
                    text: url,
                    width: 180,
                    height: 180,
                    colorDark: "#000000",
                    colorLight: "#ffffff",
                    correctLevel: QRCode.CorrectLevel.M
                });
            } catch(e) {
                // 如果QRCode库未加载，使用图片方式生成二维码
                if (qrDiv) {
                    qrDiv.innerHTML = '<img src="https://api.qrserver.com/v1/create-qr-code/?size=180x180&data=' + encodeURIComponent(url) + '" style="width:180px;height:180px;border-radius:12px;" />';
                }
            }
        }
    }

    function copySubscriptionUrl() {
        const urlText = document.getElementById('clientSubscriptionUrl').textContent;
        if (urlText) {
            navigator.clipboard.writeText(urlText).then(() => {
                alert('订阅链接已复制到剪贴板');
            }).catch(() => {
                // 降级方案
                const textarea = document.createElement('textarea');
                textarea.value = urlText;
                document.body.appendChild(textarea);
                textarea.select();
                document.execCommand('copy');
                document.body.removeChild(textarea);
                alert('订阅链接已复制到剪贴板');
            });
        }
    }

    // 页面加载完成后设置节点数监听
    window.addEventListener('load', function() {
        if (typeof setupNodeCountListeners === 'function') {
            setupNodeCountListeners();
        }
        // 初始计算一次
        if (typeof estimateNodeCount === 'function') {
            estimateNodeCount();
        }
    });
    (function() {
        'use strict';

        // ===== 1. 动态设置背景图实际宽高比（防止 aspect-ratio 占位导致图片变形） =====
        function setBgAspectRatio() {
            var bgWall = document.getElementById('bg-wall');
            if (!bgWall) return;

            var img = new Image();
            // 获取背景图URL（从CSS中提取）
            var bgImage = getComputedStyle(bgWall).backgroundImage;
            var urlMatch = bgImage.match(/url(["']?(.+?)["']?)/);
            if (!urlMatch) return;

            img.onload = function() {
                var ratio = this.height / this.width;
                bgWall.style.aspectRatio = ratio.toString();
                // 根据图片比例调整background-position
                if (ratio > 1) {
                    // 竖图：居中显示
                    bgWall.style.backgroundPosition = 'center center';
                } else {
                    // 横图：顶部居中
                    bgWall.style.backgroundPosition = 'top center';
                }
            };
            img.onerror = function() {
                // 图片加载失败，保持默认16:9
                bgWall.style.aspectRatio = '16/9';
            };
            img.src = urlMatch[1];
        }

        // ===== 2. iOS Safari 视口高度修复 =====
        function setVH() {
            var vh = window.innerHeight * 0.01;
            document.documentElement.style.setProperty('--vh', vh + 'px');

            // 安卓Chrome地址栏变化时重新计算
            var thresh = 50;
            var prevVh = window.innerHeight * 0.01;
            var isIOS = /iPad|iPhone|iPod/.test(navigator.userAgent) ||
                        (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1 && !window.MSStream);

            window.addEventListener('resize', function() {
                var currentVh = window.innerHeight * 0.01;
                // 只在高度变化超过阈值时重算（防止频繁触发）
                if (Math.abs(currentVh - prevVh) > thresh * 0.01) {
                    prevVh = currentVh;
                    setVH();
                }
            });
        }

        // ===== 3. 触屏设备优化 =====
        function initTouchOptimizations() {
            var isTouchDevice = ('ontouchstart' in window) ||
                               (navigator.maxTouchPoints > 0) ||
                               (navigator.msMaxTouchPoints > 0);

            if (isTouchDevice) {
                // 添加touch类，方便CSS针对性样式
                document.documentElement.classList.add('touch-device');

                // 禁用双击缩放（已用CSS处理，此处兜底）
                var lastTouchEnd = 0;
                document.addEventListener('touchend', function(e) {
                    var now = Date.now();
                    if (now - lastTouchEnd <= 300) {
                        e.preventDefault();
                    }
                    lastTouchEnd = now;
                }, { passive: false });
            }

            // 检测横屏
            function handleOrientation() {
                var orientation = window.orientation || 0;
                document.documentElement.setAttribute('data-orientation', orientation.toString());

                var bgWall = document.getElementById('bg-wall');
                if (bgWall) {
                    // 横屏时调整背景图位置
                    if (Math.abs(orientation) === 90) {
                        bgWall.style.backgroundPosition = 'center center';
                    } else {
                        bgWall.style.backgroundPosition = 'top center';
                    }
                }
            }

            window.addEventListener('orientationchange', handleOrientation);
            window.addEventListener('resize', handleOrientation);
        }

        // ===== 4. 防止iOS Safari输入框自动缩放 =====
        function preventIOSScale() {
            // 确保所有输入框字号>=16px（iOS会自动缩放<16px的输入框）
            var inputs = document.querySelectorAll('input, textarea');
            inputs.forEach(function(input) {
                if (input.style.fontSize && parseInt(input.style.fontSize) < 16) {
                    input.style.fontSize = '16px';
                }
            });
        }

        // ===== 5. 页面加载完成后初始化 =====
        if (document.readyState === 'loading') {
            document.addEventListener('DOMContentLoaded', function() {
                setBgAspectRatio();
                setVH();
                initTouchOptimizations();
                preventIOSScale();
            });
        } else {
            setBgAspectRatio();
            setVH();
            initTouchOptimizations();
            preventIOSScale();
        }

        // ===== 6. 图片加载完成后重新计算背景比例 =====
        window.addEventListener('load', function() {
            // 延迟执行确保图片已渲染
            setTimeout(setBgAspectRatio, 100);
        });

    })();

    /* 水波尾迹（拟真版）：指针划过，像指尖划开水面——
         ① 尾迹：沿指针路径的一条"亮边 + 暗边"，随时间变宽、变淡（水被划开的沟）
         ② 波前：不是正圆，带随机起伏；外侧一道亮（波峰）、内侧一道暗（波谷），
            形成折射的正负两瓣；受光侧再叠一条细高光弧
         ③ 振幅按 1/√r 衰减、波前越荡越软越淡，贴近水面能量扩散的样子
       纯装饰：canvas 覆盖层 pointer-events:none，不挡任何按钮/输入框。 */
    (function () {
        if (window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;

        var canvas = document.createElement('canvas');
        canvas.id = 'water-ripple';
        canvas.setAttribute('aria-hidden', 'true');
        document.body.appendChild(canvas);
        var ctx = canvas.getContext('2d');
        if (!ctx) { if (canvas.parentNode) canvas.parentNode.removeChild(canvas); return; }

        var W = 0, H = 0;
        function resize() {
            var dpr = Math.min(window.devicePixelRatio || 1, 2);
            W = window.innerWidth;
            H = window.innerHeight;
            canvas.width = Math.max(1, Math.round(W * dpr));
            canvas.height = Math.max(1, Math.round(H * dpr));
            ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        }
        resize();
        window.addEventListener('resize', resize, { passive: true });
        window.addEventListener('orientationchange', resize, { passive: true });

        var mqDark = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
        var coarse = !!(window.matchMedia && window.matchMedia('(pointer: coarse)').matches);
        var STRENGTH = 1;      // ★ 整体浓淡：0.6 更含蓄 / 1 默认 / 1.5 更明显
        var MAX_R = coarse ? 12 : 20;
        var WAKE_LIFE = 340;                              // 尾迹存活（ms）
        var LIGHT = -2.28;                                // 光源方向：左上
        var canFilter = !coarse && ('filter' in ctx);

        var ripples = [], samples = [], rafId = 0, running = false, speed = 0;

        function now() {
            return (window.performance && performance.now) ? performance.now() : Date.now();
        }
        function rnd(a, b) { return a + Math.random() * (b - a); }

        function spawn(x, y, power) {
            if (ripples.length >= MAX_R) ripples.shift();
            var p = Math.max(0.3, Math.min(1.6, power));
            ripples.push({
                x: x, y: y, born: now(),
                ttl: rnd(880, 1180) + 340 * p,
                r0: 3 + 3.5 * p,
                r1: 50 + 72 * p,
                amp: (0.5 + 0.5 * p) * STRENGTH,
                seed: Math.random() * 6.2832,
                wob: 0.03 + Math.random() * 0.03
            });
        }

        /* 水面上的圆从来不是正圆：用两个低频正弦把半径拧出起伏。
           a0/a1 给出一段弧——真实的水纹只会在一侧受光、另一侧折暗，
           所以不画完整圆环，而是画两段方向相反的月牙。 */
        function ringArc(r, seed, wob, phase, a0, a1) {
            var N = 30, i, a, m, rr, x, y;
            ctx.beginPath();
            for (i = 0; i <= N; i++) {
                a = a0 + (a1 - a0) * (i / N);
                m = 1 + wob * (Math.sin(a * 3 + seed + phase) * 0.62 +
                               Math.sin(a * 5 - seed * 1.6 - phase * 0.8) * 0.38);
                rr = r * m;
                x = Math.cos(a) * rr;
                y = Math.sin(a) * rr * 0.9;               // 略压扁：俯视水面
                if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
            }
        }

        /* 尾迹：水被指尖划开后合拢的那道沟（亮边 + 暗边） */
        function drawWake(isDark) {
            var t = now();
            while (samples.length && t - samples[0].t > WAKE_LIFE) samples.shift();
            if (samples.length < 2) return;

            var lastT = samples[samples.length - 1].t;
            var life = Math.max(0, 1 - (t - lastT) / WAKE_LIFE);
            if (life <= 0) return;

            function trace(offset) {
                var i, p, q, dx, dy, len, x, y;
                ctx.beginPath();
                for (i = 0; i < samples.length; i++) {
                    p = samples[i];
                    x = p.x; y = p.y;
                    if (offset && i < samples.length - 1) {
                        q = samples[i + 1];
                        dx = q.x - p.x; dy = q.y - p.y;
                        len = Math.sqrt(dx * dx + dy * dy) || 1;
                        x += (-dy / len) * offset;
                        y += (dx / len) * offset;
                    }
                    if (i === 0) ctx.moveTo(x, y); else ctx.lineTo(x, y);
                }
            }

            ctx.save();
            ctx.lineCap = 'round';
            ctx.lineJoin = 'round';
            ctx.globalCompositeOperation = isDark ? 'lighter' : 'source-over';
            if (canFilter) ctx.filter = 'blur(' + (coarse ? 4 : 6) + 'px)';

            // 受光的亮带
            trace(0);
            ctx.lineWidth = 10 + 9 * speed;
            ctx.strokeStyle = isDark
                ? 'rgba(150, 228, 255, ' + (0.15 * life * STRENGTH).toFixed(3) + ')'
                : 'rgba(200, 242, 255, ' + (0.36 * life * STRENGTH).toFixed(3) + ')';
            ctx.stroke();

            // 背光的暗带：沿法线偏过去，才有"沟"的立体感
            trace(7 + 4 * speed);
            ctx.lineWidth = 8 + 6 * speed;
            ctx.strokeStyle = isDark
                ? 'rgba(0, 0, 0, ' + (0.30 * life * STRENGTH).toFixed(3) + ')'
                : 'rgba(24, 92, 132, ' + (0.13 * life * STRENGTH).toFixed(3) + ')';
            ctx.stroke();
            ctx.restore();
        }

        function drawRipples(isDark) {
            var t = now(), alive = [], i, p, k, e, r, amp, w, phase, useBlur;

            for (i = 0; i < ripples.length; i++) {
                p = ripples[i];
                k = (t - p.born) / p.ttl;
                if (k >= 1) continue;
                if (k < 0) k = 0;
                alive.push(p);

                e = 1 - Math.pow(1 - k, 2.6);                 // 先快后慢地荡开
                r = p.r0 + (p.r1 - p.r0) * e;
                // 1/√r 衰减：越荡越细、越淡
                amp = p.amp * Math.pow(1 - k, 1.35) * Math.sqrt(70 / (r + 46));
                if (amp < 0.012) continue;
                w = 1.4 + 6.0 * (1 - k);                      // 波前厚度
                phase = k * 3.2;                              // 波前滚动，不是静止图形
                useBlur = canFilter && ripples.length <= 8;

                ctx.save();
                ctx.translate(p.x, p.y);
                ctx.globalCompositeOperation = isDark ? 'lighter' : 'source-over';
                if (useBlur) ctx.filter = 'blur(' + (0.5 + 1.7 * k).toFixed(2) + 'px)';

                // 背光侧：光被折走的一段暗月牙（波谷，靠内）
                ringArc(r - w * 0.5, p.seed, p.wob, phase,
                        LIGHT + Math.PI - 1.75, LIGHT + Math.PI + 1.75);
                ctx.lineWidth = w * 0.9;
                ctx.strokeStyle = isDark
                    ? 'rgba(0, 0, 0, ' + (amp * 0.38).toFixed(3) + ')'
                    : 'rgba(20, 78, 118, ' + (amp * 0.26).toFixed(3) + ')';
                ctx.stroke();

                // 受光侧：波峰把光甩回来的一段亮月牙（靠外）
                ringArc(r + w * 0.45, p.seed, p.wob, phase, LIGHT - 1.7, LIGHT + 1.7);
                ctx.lineWidth = w * 0.92;
                ctx.strokeStyle = isDark
                    ? 'rgba(130, 220, 255, ' + (amp * 0.44).toFixed(3) + ')'
                    : 'rgba(198, 240, 255, ' + (amp * 0.92).toFixed(3) + ')';
                ctx.stroke();

                // 最亮的镜面高光：受光侧更窄的一段
                ringArc(r + w * 0.45, p.seed, p.wob, phase, LIGHT - 0.62, LIGHT + 0.62);
                ctx.lineWidth = Math.max(0.9, w * 0.3);
                ctx.strokeStyle = isDark
                    ? 'rgba(225, 250, 255, ' + (amp * 0.6).toFixed(3) + ')'
                    : 'rgba(216, 250, 255, ' + (amp * 0.98).toFixed(3) + ')';
                ctx.stroke();

                // 水面被顶起的"透镜"：一圈很淡的厚度感
                if (k < 0.75) {
                    var g = ctx.createRadialGradient(0, 0, r * 0.42, 0, 0, r);
                    g.addColorStop(0, 'rgba(255, 255, 255, 0)');
                    g.addColorStop(0.66, isDark
                        ? 'rgba(120, 210, 255, ' + (amp * 0.10).toFixed(3) + ')'
                        : 'rgba(255, 255, 255, ' + (amp * 0.15).toFixed(3) + ')');
                    g.addColorStop(1, 'rgba(255, 255, 255, 0)');
                    ctx.beginPath();
                    ctx.ellipse(0, 0, r, r * 0.9, 0, 0, 6.2832);
                    ctx.fillStyle = g;
                    ctx.fill();
                }
                ctx.restore();
            }
            ripples = alive;
        }

        function draw() {
            var isDark = !!(mqDark && mqDark.matches);
            ctx.clearRect(0, 0, W, H);
            drawWake(isDark);
            drawRipples(isDark);
            speed *= 0.9;                                       // 松开后速度自然衰减

            var t = now();
            var wakeAlive = samples.length >= 2 && (t - samples[samples.length - 1].t) < WAKE_LIFE;
            if (ripples.length || wakeAlive) {
                rafId = requestAnimationFrame(draw);
            } else {
                running = false;
                ctx.clearRect(0, 0, W, H);
            }
        }

        function start() {
            if (running) return;
            running = true;
            rafId = requestAnimationFrame(draw);
        }

        var last = null;
        function move(x, y) {
            var t = now();
            samples.push({ x: x, y: y, t: t });
            if (samples.length > 26) samples.shift();

            if (!last || t - last.t > 400) {
                last = { x: x, y: y, t: t, sx: x, sy: y, st: t };
                spawn(x, y, 0.85);
                start();
                return;
            }

            var dx = x - last.x, dy = y - last.y;
            var dt = Math.max(1, t - last.t);
            var v = Math.sqrt(dx * dx + dy * dy) / dt;          // px/ms
            speed = Math.min(1, speed * 0.72 + Math.min(1, v / 1.1) * 0.28);

            var sdx = x - last.sx, sdy = y - last.sy;
            var gap = 26 + 26 * speed;                          // 划得越快，波前越稀、越大
            if (Math.sqrt(sdx * sdx + sdy * sdy) > gap || t - last.st > 120) {
                spawn(x, y, 0.5 + 0.8 * speed + rnd(0, 0.16));
                last.sx = x; last.sy = y; last.st = t;
            }
            last.x = x; last.y = y; last.t = t;
            start();
        }

        window.addEventListener('pointermove', function (e) {
            move(e.clientX, e.clientY);
        }, { passive: true });

        // 触摸回退：页面滚动时部分浏览器会停发 pointermove
        window.addEventListener('touchmove', function (e) {
            if (e.touches && e.touches.length) move(e.touches[0].clientX, e.touches[0].clientY);
        }, { passive: true });

        // 按下/点击：像一滴水落下来，激起一圈大的
        function burst(e) {
            var x = e.clientX, y = e.clientY;
            if (x == null && e.touches && e.touches.length) { x = e.touches[0].clientX; y = e.touches[0].clientY; }
            if (x == null) return;
            spawn(x, y, 1.45);
            start();
        }
        window.addEventListener('pointerdown', burst, { passive: true });
        window.addEventListener('touchstart', burst, { passive: true });

        document.addEventListener('visibilitychange', function () {
            if (document.hidden) {
                ripples = [];
                samples = [];
                if (rafId) { cancelAnimationFrame(rafId); rafId = 0; }
                running = false;
                try { ctx.clearRect(0, 0, W, H); } catch (e) { }
            }
        });
    })();

(function () {
    document.addEventListener('click', function (event) {
        var trigger = event.target.closest('[data-action]');
        if (!trigger) return;
        var action = trigger.getAttribute('data-action');
        var handler = window[action];
        if (typeof handler !== 'function') return;
        var args = [];
        try { args = JSON.parse(trigger.getAttribute('data-args') || '[]'); } catch (error) { return; }
        handler.apply(null, args);
    });
})();
