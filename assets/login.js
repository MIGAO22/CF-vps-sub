var BG_IMAGE_URL="https://uapis.cn/api/v1/random/image?category=furry";
var BG_IMAGE_URL_FALLBACK="https://imgapi.lie.moe/random";
var bgEnabled=true;var bgLoaded=false;
function initBackground(){
    var saved=localStorage.getItem("bgEnabled");
    if(saved!==null){bgEnabled=saved==="true";}
    applyBackground();
}
function applyBackground(){
    var bgWall=document.getElementById("bg-wall");
    var bgSwitch=document.getElementById("bgSwitch");
    if(!bgEnabled){
        bgWall.classList.add("hidden");
        bgSwitch.classList.remove("active");
        document.body.classList.add("no-bg");
        return;
    }
    document.body.classList.remove("no-bg");
    bgSwitch.classList.add("active");
    if(bgLoaded){bgWall.classList.remove("hidden");return;}
    var img=new Image();
    img.onload=function(){
        bgLoaded=true;
        var bgUrl=BG_IMAGE_URL+(BG_IMAGE_URL.indexOf("?")>=0?"&":"?")+"t="+Date.now();
        bgWall.style.backgroundImage = "url('" + bgUrl + "')";
        bgWall.style.aspectRatio=img.naturalWidth+" / "+Math.max(1,img.naturalHeight);
        bgWall.classList.remove("hidden");
        console.log("背景图加载成功");
    };
    img.onerror=function(){
        console.log("主背景API加载失败，尝试备用API...");
        var img2=new Image();
        img2.onload=function(){
            bgLoaded=true;
            var fallbackUrl=BG_IMAGE_URL_FALLBACK+(BG_IMAGE_URL_FALLBACK.indexOf("?")>=0?"&":"?")+"t="+Date.now();
            bgWall.style.backgroundImage = "url('" + fallbackUrl + "')";
            bgWall.style.aspectRatio=img2.naturalWidth+" / "+Math.max(1,img2.naturalHeight);
            bgWall.classList.remove("hidden");
            console.log("备用背景API加载成功");
        };
        img2.onerror=function(){
            bgLoaded=false;
            bgWall.classList.add("hidden");
            console.log("备用背景API也加载失败，已禁用背景");
            bgEnabled=false;
            localStorage.setItem("bgEnabled","false");
            bgSwitch.classList.remove("active");
        };
        img2.src=BG_IMAGE_URL_FALLBACK+(BG_IMAGE_URL_FALLBACK.indexOf("?")>=0?"&":"?")+"t="+Date.now();
    };
    var cacheBustUrl=BG_IMAGE_URL+(BG_IMAGE_URL.indexOf("?")>=0?"&":"?")+"t="+Date.now();
    img.src=cacheBustUrl;
}
function toggleBackground(){
    bgEnabled=!bgEnabled;
    localStorage.setItem("bgEnabled",bgEnabled.toString());
    if(bgEnabled){
        bgLoaded=false;
    }
    applyBackground();
}
window.addEventListener("load",initBackground);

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
        var handler = window[trigger.getAttribute('data-action')];
        if (typeof handler === 'function') handler();
    });
})();
