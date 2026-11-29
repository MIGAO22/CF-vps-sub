#!/usr/bin/env sh
set -eu

REPO="MIGAO22/CF-vps-sub"
DEFAULT_PORT=6699
PORT=${CF_SUB_PORT:-$DEFAULT_PORT}
PORT_SET=0
PASSWORD=${CF_SUB_PASSWORD:-}
PASSWORD_SET=0
VERSION=${CF_SUB_VERSION:-latest}
NO_MENU=0
ENV_FILE=/etc/cf-vps-sub.env

usage() {
    cat <<'EOF'
用法: sudo sh deploy.sh [选项]

自动下载 Release、校验 SHA256、生成凭据并安装 systemd 服务。

选项:
  --port <1-65535>     对外端口，默认 6699
  --password <密码>    管理页密码，默认随机生成
  --version <版本>     Release 版本，默认 latest，例如 v0.2.0
  --no-menu           安装后不进入交互菜单
  -h, --help           显示帮助
EOF
}

fail() {
    echo "错误: $*" >&2
    exit 1
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --port)
            [ "$#" -ge 2 ] || fail "--port 缺少参数"
            PORT=$2
            PORT_SET=1
            shift 2
            ;;
        --port=*)
            PORT=${1#*=}
            PORT_SET=1
            shift
            ;;
        --password)
            [ "$#" -ge 2 ] || fail "--password 缺少参数"
            PASSWORD=$2
            PASSWORD_SET=1
            shift 2
            ;;
        --password=*)
            PASSWORD=${1#*=}
            PASSWORD_SET=1
            shift
            ;;
        --version)
            [ "$#" -ge 2 ] || fail "--version 缺少参数"
            VERSION=$2
            shift 2
            ;;
        --version=*)
            VERSION=${1#*=}
            shift
            ;;
        --no-menu)
            NO_MENU=1
            shift
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            fail "未知参数: $1"
            ;;
    esac
done

case "$PORT" in
    ''|*[!0-9]*) fail "端口必须是数字" ;;
esac
[ "$PORT" -ge 1 ] && [ "$PORT" -le 65535 ] || fail "端口必须在 1-65535 之间"

CR=$(printf '\r')
case "$PASSWORD" in
    *'
'*) fail "密码不能包含换行" ;;
    *"$CR"*) fail "密码不能包含回车" ;;
esac
[ -n "$VERSION" ] || fail "版本不能为空"

if [ "$(id -u)" -ne 0 ]; then
    fail "请使用 sudo 或 root 运行"
fi

for cmd in curl tar sha256sum systemctl useradd install mktemp awk sed od tr uname sleep chmod mv; do
    command -v "$cmd" >/dev/null 2>&1 || fail "缺少命令: $cmd"
done

case "$(uname -m)" in
    x86_64|amd64) ARCH=x86_64 ;;
    aarch64|arm64) ARCH=aarch64 ;;
    *) fail "不支持的 CPU 架构: $(uname -m)" ;;
esac

read_env() {
    awk -v key="$1" 'BEGIN { found = 0 } index($0, key "=") == 1 { found = 1; sub(/^[^=]*=/, ""); if ((substr($0, 1, 1) == "\"" && substr($0, length($0), 1) == "\"") || (substr($0, 1, 1) == "\047" && substr($0, length($0), 1) == "\047")) $0 = substr($0, 2, length($0) - 2); print; exit } END { if (!found) exit 1 }' "$ENV_FILE"
}

set_env() {
    key=$1
    value=$2
    dotenv_escaped=$(printf '%s' "$value" | sed 's/[\\"$]/\\&/g')
    quoted="\"$dotenv_escaped\""
    tmp="${ENV_FILE}.tmp.$$"
    found=0
    while IFS= read -r line || [ -n "$line" ]; do
        case "$line" in
            "$key"=*)
                printf '%s=%s\n' "$key" "$quoted"
                found=1
                ;;
            *) printf '%s\n' "$line" ;;
        esac
    done < "$ENV_FILE" > "$tmp"
    if [ "$found" -eq 0 ]; then
        printf '%s=%s\n' "$key" "$quoted" >> "$tmp"
    fi
    chmod 0600 "$tmp"
    mv "$tmp" "$ENV_FILE"
}

generate_token() {
    if command -v openssl >/dev/null 2>&1; then
        openssl rand -hex 24
    else
        od -An -N24 -tx1 /dev/urandom | tr -d ' \n'
    fi
}

GENERATED_PASSWORD=0
PRESERVE_PASSWORD=0
if [ -f "$ENV_FILE" ]; then
    if [ "$PORT_SET" -eq 0 ] && [ -z "${CF_SUB_PORT:-}" ]; then
        EXISTING_PORT=$(read_env CF_SUB_PORT || true)
        case "$EXISTING_PORT" in
            ''|*[!0-9]*) ;;
            *) PORT=$EXISTING_PORT ;;
        esac
    fi
    if [ "$PASSWORD_SET" -eq 0 ] && [ -z "${CF_SUB_PASSWORD:-}" ]; then
        PASSWORD=$(read_env CF_SUB_PASSWORD || true)
        [ -z "$PASSWORD" ] || PRESERVE_PASSWORD=1
    fi
fi

case "$PORT" in
    ''|*[!0-9]*) fail "现有配置中的端口无效" ;;
esac
[ "$PORT" -ge 1 ] && [ "$PORT" -le 65535 ] || fail "现有配置中的端口无效"

if [ -z "$PASSWORD" ]; then
    PASSWORD=$(generate_token)
    GENERATED_PASSWORD=1
fi

SESSION_SECRET=""
PRESERVE_SESSION_SECRET=0
if [ -f "$ENV_FILE" ]; then
    SESSION_SECRET=$(read_env CF_SUB_SESSION_SECRET || true)
fi
if [ -n "$SESSION_SECRET" ] && [ "${#SESSION_SECRET}" -ge 32 ]; then
    PRESERVE_SESSION_SECRET=1
else
    SESSION_SECRET=$(generate_token)
fi

case "$VERSION" in
    latest) RELEASE_BASE="https://github.com/$REPO/releases/latest/download" ;;
    v*) RELEASE_BASE="https://github.com/$REPO/releases/download/$VERSION" ;;
    *) VERSION="v$VERSION"; RELEASE_BASE="https://github.com/$REPO/releases/download/$VERSION" ;;
esac

ASSET="cf-vps-sub-$ARCH-unknown-linux-gnu.tar.gz"
TMP_DIR=$(mktemp -d)
trap 'rm -rf "$TMP_DIR"' EXIT
trap 'exit 1' HUP INT TERM

echo "正在下载 $ASSET ..."
curl -fL --retry 3 --retry-all-errors --connect-timeout 10 --max-time 180 \
    "$RELEASE_BASE/$ASSET" -o "$TMP_DIR/$ASSET"
curl -fL --retry 3 --retry-all-errors --connect-timeout 10 --max-time 60 \
    "$RELEASE_BASE/SHA256SUMS" -o "$TMP_DIR/SHA256SUMS"
(
    cd "$TMP_DIR"
    sha256sum -c --ignore-missing SHA256SUMS
)
tar -xzf "$TMP_DIR/$ASSET" -C "$TMP_DIR"
PACKAGE="$TMP_DIR/${ASSET%.tar.gz}"
[ -f "$PACKAGE/cf-vps-sub" ] || fail "Release 包中缺少二进制"
[ -f "$PACKAGE/deploy/install.sh" ] || fail "Release 包中缺少安装脚本"
[ -f "$PACKAGE/.env.example" ] || fail "Release 包中缺少环境变量示例"

if [ ! -f "$ENV_FILE" ]; then
    install -m 0600 "$PACKAGE/.env.example" "$ENV_FILE"
fi
set_env CF_SUB_HOST 0.0.0.0
set_env CF_SUB_PORT "$PORT"
if [ "$PRESERVE_PASSWORD" -eq 0 ]; then
    set_env CF_SUB_PASSWORD "$PASSWORD"
fi
if [ "$PRESERVE_SESSION_SECRET" -eq 0 ]; then
    set_env CF_SUB_SESSION_SECRET "$SESSION_SECRET"
fi
chmod 0600 "$ENV_FILE"

sh "$PACKAGE/deploy/install.sh" "$PACKAGE/cf-vps-sub"

BASE_PATH=$(read_env CF_SUB_BASE_PATH || true)
while [ "${BASE_PATH%/}" != "$BASE_PATH" ]; do
    BASE_PATH=${BASE_PATH%/}
done
if [ -n "$BASE_PATH" ]; then
    case "$BASE_PATH" in
        /*) ;;
        *) BASE_PATH="/$BASE_PATH" ;;
    esac
fi
HEALTH_URL="http://127.0.0.1:$PORT$BASE_PATH/health"
READY=0
for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
    if curl -fsS --max-time 2 "$HEALTH_URL" >/dev/null 2>&1; then
        READY=1
        break
    fi
    sleep 1
done
if [ "$READY" -ne 1 ]; then
    systemctl --no-pager --full status cf-vps-sub >&2 || true
    fail "服务启动失败，请检查 journalctl -u cf-vps-sub"
fi

SERVER_IP=$(hostname -I 2>/dev/null | awk '{print $1}' || true)
[ -n "$SERVER_IP" ] || SERVER_IP="<服务器IP>"

echo
echo "部署完成"
echo "访问地址: http://$SERVER_IP:$PORT$BASE_PATH/"
echo "配置文件: $ENV_FILE"
if [ "$GENERATED_PASSWORD" -eq 1 ]; then
    echo "管理密码: $PASSWORD"
else
    echo "管理密码: 已使用你设置的值"
fi
echo "如启用了防火墙，请放行 TCP $PORT；脚本不会自动修改防火墙规则。"
echo "管理菜单：sudo cf-vps-sub-manage，或输入 sudo c 唤出列表。"

if [ "$NO_MENU" -eq 0 ] && [ "${CF_SUB_NO_MENU:-0}" != "1" ] && [ -t 0 ] && [ -t 1 ] && [ -x /usr/local/bin/cf-vps-sub-manage ]; then
    exec /usr/local/bin/cf-vps-sub-manage
fi
