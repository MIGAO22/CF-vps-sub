#!/usr/bin/env bash
set -euo pipefail

REPO_URL="https://github.com/MIGAO22/CF-vps-sub"
ENV_FILE="/etc/cf-vps-sub.env"
SERVICE="cf-vps-sub"
LIB_DIR="/usr/local/lib/cf-vps-sub"
MENU_PATH="/usr/local/bin/cf-vps-sub-manage"
CADDY_SITE="/etc/caddy/conf.d/cf-vps-sub.caddy"

fail() {
    echo "错误: $*" >&2
}

confirm() {
    local answer
    read -r -p "$1 [y/N]: " answer
    [[ "$answer" == "y" || "$answer" == "Y" || "$answer" == "yes" || "$answer" == "YES" ]]
}

read_env() {
    awk -v key="$1" 'BEGIN { found = 0 } index($0, key "=") == 1 { found = 1; sub(/^[^=]*=/, ""); if ((substr($0, 1, 1) == "\"" && substr($0, length($0), 1) == "\"") || (substr($0, 1, 1) == "\047" && substr($0, length($0), 1) == "\047")) $0 = substr($0, 2, length($0) - 2); print; exit } END { if (!found) exit 1 }' "$ENV_FILE"
}

set_env() {
    local key=$1 value=$2 quoted tmp line found=0
    local escaped
    escaped=$(printf '%s' "$value" | sed 's/[\\"$]/\\&/g')
    quoted="\"$escaped\""
    tmp="${ENV_FILE}.tmp.$$"
    while IFS= read -r line || [[ -n "$line" ]]; do
        case "$line" in
            "$key"=*)
                printf '%s=%s\n' "$key" "$quoted"
                found=1
                ;;
            *) printf '%s\n' "$line" ;;
        esac
    done < "$ENV_FILE" > "$tmp"
    if [[ "$found" -eq 0 ]]; then
        printf '%s=%s\n' "$key" "$quoted" >> "$tmp"
    fi
    chmod 0600 "$tmp"
    mv "$tmp" "$ENV_FILE"
}

current_port() {
    local value
    value=$(read_env CF_SUB_PORT 2>/dev/null || true)
    [[ "$value" =~ ^[0-9]+$ ]] || value=6699
    echo "$value"
}

current_base_path() {
    local value
    value=$(read_env CF_SUB_BASE_PATH 2>/dev/null || true)
    while [[ "${value%/}" != "$value" ]]; do
        value=${value%/}
    done
    if [[ -n "$value" && "$value" != /* ]]; then
        value="/$value"
    fi
    echo "$value"
}

health_url() {
    printf 'http://127.0.0.1:%s%s/health' "$(current_port)" "$(current_base_path)"
}

pause() {
    read -r -p "按回车返回菜单..." _ || true
}

show_status() {
    systemctl --no-pager --full status "$SERVICE" || true
}

restart_and_check() {
    local url
    url=$(health_url)
    if ! systemctl restart "$SERVICE"; then
        journalctl -u "$SERVICE" -n 80 --no-pager || true
        return 1
    fi
    for _ in {1..15}; do
        if curl -fsS --max-time 2 "$url" >/dev/null 2>&1; then
            echo "服务已启动，健康检查通过。"
            return 0
        fi
        sleep 1
    done
    echo "健康检查失败：$url" >&2
    journalctl -u "$SERVICE" -n 80 --no-pager || true
    return 1
}

apply_env_changes() {
    local backup
    backup=$(mktemp)
    cp "$ENV_FILE" "$backup"
    while (( $# > 0 )); do
        if ! set_env "$1" "$2"; then
            cp "$backup" "$ENV_FILE"
            rm -f "$backup"
            fail "写入配置失败，已恢复原配置"
            return 1
        fi
        shift 2
    done
    if restart_and_check; then
        rm -f "$backup"
        return 0
    fi
    cp "$backup" "$ENV_FILE"
    rm -f "$backup"
    systemctl restart "$SERVICE" >/dev/null 2>&1 || true
    fail "服务未能启动，已恢复原配置"
    return 1
}

show_logs() {
    journalctl -u "$SERVICE" -n 120 --no-pager || true
    pause
}

open_specific_port() {
    local port=$1
    if command -v ufw >/dev/null 2>&1; then
        ufw allow "$port/tcp" || echo "ufw 放行失败，请手动执行：ufw allow $port/tcp" >&2
    elif command -v firewall-cmd >/dev/null 2>&1; then
        firewall-cmd --permanent --add-port="$port/tcp" || echo "firewalld 放行失败，请手动放行 $port/tcp" >&2
        firewall-cmd --reload || true
    elif command -v iptables >/dev/null 2>&1; then
        if ! iptables -C INPUT -p tcp --dport "$port" -m state --state NEW -j ACCEPT >/dev/null 2>&1; then
            iptables -A INPUT -p tcp --dport "$port" -m state --state NEW -j ACCEPT || echo "iptables 放行失败，请手动放行 $port/tcp" >&2
        fi
    else
        echo "未检测到 ufw/firewalld/iptables，请手动放行 TCP $port。"
    fi
}

open_current_port() {
    local port
    port=$(current_port)
    if confirm "确认在防火墙中放行 TCP $port？"; then
        open_specific_port "$port"
        echo "端口处理完成。"
    else
        echo "已取消。"
    fi
    pause
}

change_port() {
    local old new
    old=$(current_port)
    read -r -p "新端口 [$old]: " new
    new=${new:-$old}
    if [[ ! "$new" =~ ^[0-9]+$ ]] || (( new < 1 || new > 65535 )); then
        fail "端口必须在 1-65535 之间"
        pause
        return
    fi
    if ! apply_env_changes CF_SUB_PORT "$new"; then
        pause
        return
    fi
    if confirm "是否同时放行新端口 TCP $new？"; then
        open_specific_port "$new"
    fi
    echo "当前端口：$new"
    pause
}

random_token() {
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -hex 24
    else
        od -An -N24 -tx1 /dev/urandom | tr -d ' \n'
    fi
}

change_password() {
    local first second secret
    read -r -s -p "新登录密码: " first
    echo
    read -r -s -p "再次输入密码: " second
    echo
    if [[ -z "$first" || "$first" != "$second" ]]; then
        fail "两次密码不一致或密码为空"
        pause
        return
    fi
    if (( ${#first} > 1024 )); then
        fail "密码过长"
        pause
        return
    fi
    secret=$(random_token)
    local credential_file
    credential_file=$(read_env CF_SUB_CREDENTIALS_FILE 2>/dev/null || echo "/var/lib/cf-vps-sub/credentials.json")
    rm -f "$credential_file"
    if ! apply_env_changes CF_SUB_PASSWORD "$first" CF_SUB_SESSION_SECRET "$secret"; then
        pause
        return
    fi
    echo "登录密码已更新，旧会话已失效。"
    pause
}

normalize_base_path() {
    local value=$1
    value=${value%/}
    if [[ -z "$value" || "$value" == "/" ]]; then
        echo ""
        return
    fi
    [[ "$value" == /* ]] || value="/$value"
    if [[ ! "$value" =~ ^/[A-Za-z0-9._/-]+$ ]] || [[ "$value" == *"//"* ]] || (( ${#value} > 128 )); then
        return 1
    fi
    local segment
    local -a segments
    IFS='/' read -r -a segments <<< "$value"
    for segment in "${segments[@]}"; do
        [[ "$segment" == "." || "$segment" == ".." ]] && return 1
    done
    echo "$value"
}

change_base_path() {
    local current input normalized
    current=$(current_base_path)
    echo "当前访问路径：${current:-/}"
    read -r -p "新访问路径（留空为根路径，例如 /cf）: " input
    if ! normalized=$(normalize_base_path "$input"); then
        fail "访问路径只能包含字母、数字、斜杠、点、横线和下划线"
        pause
        return
    fi
    if ! apply_env_changes CF_SUB_BASE_PATH "$normalized"; then
        pause
        return
    fi
    echo "当前访问路径：${normalized:-/}"
    pause
}

validate_sources() {
    local value=$1 allowed=$2 item
    local -a items
    IFS=',' read -r -a items <<< "$value"
    (( ${#items[@]} > 0 )) || return 1
    for item in "${items[@]}"; do
        item=${item//[[:space:]]/}
        [[ -n "$item" ]] || return 1
        [[ ",$allowed," == *",$item,"* ]] || return 1
    done
}

edit_sources() {
    local ip domain input domain_input
    ip=$(read_env CF_SUB_DEFAULT_IP_SOURCES 2>/dev/null || echo "vvhan,hostmonit,bestproxy")
    domain=$(read_env CF_SUB_DEFAULT_DOMAIN_SOURCES 2>/dev/null || echo "default,community,official")
    echo "可选 IP 来源：default,vvhan,hostmonit,bestproxy,dynamic,wetest,uouin,xinyitang3,tiancheng,s5gy,gslege,junzhen,svip,loveztm,ymyuuu,yuanxiawan,cmliu,joname1,jiechaocc,ahang39"
    read -r -p "优选 IP 来源 [$ip]: " input
    input=${input:-$ip}
    if ! validate_sources "$input" "default,vvhan,hostmonit,bestproxy,dynamic,wetest,uouin,xinyitang3,tiancheng,s5gy,gslege,junzhen,svip,loveztm,ymyuuu,yuanxiawan,cmliu,joname1,jiechaocc,ahang39"; then
        fail "IP 来源无效"
        pause
        return
    fi
    echo "可选域名来源：default,community,official"
    read -r -p "优选域名来源 [$domain]: " domain_input
    domain_input=${domain_input:-$domain}
    if ! validate_sources "$domain_input" "default,community,official"; then
        fail "域名来源无效"
        pause
        return
    fi
    if ! apply_env_changes CF_SUB_DEFAULT_IP_SOURCES "$input" CF_SUB_DEFAULT_DOMAIN_SOURCES "$domain_input"; then
        pause
        return
    fi
    echo "默认来源已更新。"
    pause
}

change_converter() {
    local current input
    current=$(read_env CF_SUB_CONVERTER_URL 2>/dev/null || echo "https://url.v1.mk/sub")
    read -r -p "订阅转换地址 [$current]: " input
    if [[ -z "$input" ]]; then
        echo "订阅转换地址保持不变。"
        pause
        return
    fi
    if [[ ! "$input" =~ ^https?://([A-Za-z0-9.-]+|\[[0-9A-Fa-f:.]+\])(:[0-9]+)?([/?#][^[:space:]]*)?$ ]]; then
        fail "转换地址必须是 HTTP(S) URL"
        pause
        return
    fi
    if ! apply_env_changes CF_SUB_CONVERTER_URL "$input"; then
        pause
        return
    fi
    echo "订阅转换地址已更新。"
    pause
}

update_service() {
    if [[ ! -f "$LIB_DIR/deploy.sh" ]]; then
        fail "找不到更新脚本，请重新运行一键部署"
        pause
        return
    fi
    CF_SUB_NO_MENU=1 bash "$LIB_DIR/deploy.sh" --port "$(current_port)" --no-menu
    pause
    exec "$MENU_PATH"
}

uninstall_service() {
    local answer
    read -r -p "确认卸载？输入 UNINSTALL 继续: " answer
    if [[ "$answer" != "UNINSTALL" ]]; then
        echo "已取消。"
        pause
        return
    fi
    systemctl stop "$SERVICE" || true
    systemctl disable "$SERVICE" || true
    if [[ -f "$CADDY_SITE" ]]; then
        rm -f "$CADDY_SITE"
        if systemctl is-active --quiet caddy; then
            systemctl reload caddy || true
        fi
    fi
    rm -f /etc/systemd/system/cf-vps-sub.service
    rm -f /usr/local/bin/cf-vps-sub
    rm -f "$MENU_PATH"
    if [[ -f /usr/local/bin/c ]] && grep -Fq 'cf-vps-sub 管理菜单快捷入口' /usr/local/bin/c; then
        rm -f /usr/local/bin/c
    fi
    rm -rf "$LIB_DIR" /var/lib/cf-vps-sub
    rm -f "$ENV_FILE"
    if id cf-vps-sub >/dev/null 2>&1; then
        userdel cf-vps-sub || true
    fi
    systemctl daemon-reload
    echo "服务、配置和管理脚本已卸载；防火墙规则与 Caddy 本体未自动删除。"
    exit 0
}

install_caddy() {
    if command -v caddy >/dev/null 2>&1; then
        return
    fi
    if ! command -v apt-get >/dev/null 2>&1; then
        fail "当前仅支持 apt 系 Linux 自动安装 Caddy，请先手动安装"
        return 1
    fi
    echo "将通过 Caddy 官方软件源安装 Caddy。"
    apt-get update
    apt-get install -y ca-certificates curl debian-keyring debian-archive-keyring apt-transport-https gnupg
    curl -fsSL https://dl.caddy.com/caddy.deb.txt | gpg --batch --yes --dearmor -o /usr/share/keyrings/caddy-stable-archive-keyring.gpg
    local codename
    codename=$(. /etc/os-release; echo "${VERSION_CODENAME:-${UBUNTU_CODENAME:-}}")
    if [[ -z "$codename" ]]; then
        fail "无法识别系统版本代号"
        return 1
    fi
    echo "deb [signed-by=/usr/share/keyrings/caddy-stable-archive-keyring.gpg] https://dl.caddy.com/deb $codename main" > /etc/apt/sources.list.d/caddy-stable.list
    apt-get update
    apt-get install -y caddy
}

valid_address() {
    local value=$1 octet
    local -a octets
    if [[ "$value" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        IFS='.' read -r -a octets <<< "$value"
        for octet in "${octets[@]}"; do
            (( octet >= 0 && octet <= 255 )) || return 1
        done
        return 0
    fi
    if [[ "$value" == *:* && "$value" =~ ^[0-9A-Fa-f:.]+$ ]]; then
        return 0
    fi
    [[ "$value" =~ ^[A-Za-z0-9.-]+$ && "$value" == *.* && "$value" != *".."* ]]
}

setup_ssl() {
    local address port base url_host cert_note tmp_dir old_config_backup old_site_backup
    read -r -p "域名或公网 IP（不要填写 http:// 或端口）: " address
    address=${address%/}
    if [[ "$address" == \[*\] ]]; then
        address=${address:1:${#address}-2}
    fi
    if ! valid_address "$address"; then
        fail "域名或 IP 格式无效"
        pause
        return
    fi
    if ! confirm "将安装/配置 Caddy，并放行 80、443 端口，是否继续？"; then
        echo "已取消。"
        pause
        return
    fi
    install_caddy
    mkdir -p /etc/caddy/conf.d
    tmp_dir=$(mktemp -d)
    old_config_backup="$tmp_dir/Caddyfile.old"
    old_site_backup="$tmp_dir/cf-vps-sub.caddy.old"
    [[ ! -f /etc/caddy/Caddyfile ]] || cp /etc/caddy/Caddyfile "$old_config_backup"
    [[ ! -f "$CADDY_SITE" ]] || cp "$CADDY_SITE" "$old_site_backup"
    mkdir -p "$tmp_dir/conf.d"
    if [[ -f /etc/caddy/Caddyfile ]]; then
        sed "s|/etc/caddy/conf.d/|$tmp_dir/conf.d/|g" /etc/caddy/Caddyfile > "$tmp_dir/Caddyfile"
    else
        printf 'import %s/conf.d/*.caddy\n' "$tmp_dir" > "$tmp_dir/Caddyfile"
    fi
    if ! grep -Eq "^[[:space:]]*import[[:space:]]+.*${tmp_dir}/conf.d/" "$tmp_dir/Caddyfile"; then
        printf '\nimport %s/conf.d/*.caddy\n' "$tmp_dir" >> "$tmp_dir/Caddyfile"
    fi
    shopt -s nullglob
    for site in /etc/caddy/conf.d/*.caddy; do
        [[ "$site" == "$CADDY_SITE" ]] || cp "$site" "$tmp_dir/conf.d/"
    done
    shopt -u nullglob
    port=$(current_port)
    base=$(current_base_path)
    url_host=$address
    [[ "$address" != *:* ]] || url_host="[$address]"
    cat > "$tmp_dir/conf.d/cf-vps-sub.caddy" <<EOF
$address {
    encode zstd gzip
    reverse_proxy 127.0.0.1:$port
}
EOF
    if ! caddy validate --config "$tmp_dir/Caddyfile" --adapter caddyfile; then
        rm -rf "$tmp_dir"
        fail "Caddy 配置校验失败，现有配置未修改"
        pause
        return
    fi
    install -m 0644 "$tmp_dir/conf.d/cf-vps-sub.caddy" "$CADDY_SITE"
    if [[ -f "$old_config_backup" ]]; then
        cp "$old_config_backup" /etc/caddy/Caddyfile
    else
        printf 'import /etc/caddy/conf.d/*.caddy\n' > /etc/caddy/Caddyfile
    fi
    if ! grep -Eq '^[[:space:]]*import[[:space:]]+/etc/caddy/conf.d/' /etc/caddy/Caddyfile; then
        printf '\nimport /etc/caddy/conf.d/*.caddy\n' >> /etc/caddy/Caddyfile
    fi
    open_specific_port 80
    open_specific_port 443
    if ! systemctl enable --now caddy || ! systemctl reload caddy; then
        if [[ -f "$old_config_backup" ]]; then
            cp "$old_config_backup" /etc/caddy/Caddyfile
        else
            rm -f /etc/caddy/Caddyfile
        fi
        if [[ -f "$old_site_backup" ]]; then
            cp "$old_site_backup" "$CADDY_SITE"
        else
            rm -f "$CADDY_SITE"
        fi
        systemctl reload caddy >/dev/null 2>&1 || true
        rm -rf "$tmp_dir"
        fail "Caddy 启动或重载失败，已恢复原配置"
        pause
        return
    fi
    rm -rf "$tmp_dir"
    if ! apply_env_changes CF_SUB_COOKIE_SECURE true CF_SUB_DOMAIN "$address"; then
        pause
        return
    fi
    if [[ "$address" =~ ^[0-9.]+$ || "$address" == *:* ]]; then
        cert_note="IP 使用 Caddy 本地 CA 自签名证书并自动续期；客户端需手动信任，不属于公共受信证书。"
    else
        cert_note="域名公共证书由 Caddy 自动申请和续期。"
    fi
    echo "HTTPS 地址：https://$url_host$base/"
    echo "$cert_note"
    echo "请确认域名已解析到本机，且 80/443 未被占用。"
    pause
}

show_menu() {
    echo
    echo "================ CF-vps-sub 管理菜单 ================"
    echo "当前端口：$(current_port)    访问路径：$(current_base_path)/"
    echo "  1) 启动                         2) 停止"
    echo "  3) 重启                         4) 查看日志"
    echo "  5) Github 项目                  6) 放行端口"
    echo "  7) 改端口                       8) 改登录密码"
    echo "  9) 改访问路径                  10) 优选 IP/域名来源编辑"
    echo " 11) 自定义订阅转换地址          12) 更新"
    echo " 13) 卸载                        14) 域名/IP SSL 证书申请（自动续期）"
    echo "  c) 唤出菜单列表                 0) 退出"
    echo "======================================================"
}

main() {
    if (( EUID != 0 )); then
        fail "请使用 sudo 运行"
        exit 1
    fi
    if [[ ! -f "$ENV_FILE" ]]; then
        fail "未找到 $ENV_FILE，请先运行一键部署"
        exit 1
    fi
    local choice
    while true; do
        show_menu
        read -r -p "请选择: " choice || exit 0
        case "$choice" in
            1) systemctl start "$SERVICE"; show_status; pause ;;
            2) systemctl stop "$SERVICE"; show_status; pause ;;
            3) restart_and_check || true; show_status; pause ;;
            4) show_logs ;;
            5) echo "$REPO_URL"; pause ;;
            6) open_current_port ;;
            7) change_port ;;
            8) change_password ;;
            9) change_base_path ;;
            10) edit_sources ;;
            11) change_converter ;;
            12) update_service ;;
            13) uninstall_service ;;
            14) setup_ssl ;;
            c|C) ;;
            0) exit 0 ;;
            *) echo "无效选项"; pause ;;
        esac
    done
}

main "$@"
