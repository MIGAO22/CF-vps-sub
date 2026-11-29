#!/usr/bin/env sh
set -eu

if [ "$(id -u)" -ne 0 ]; then
    echo "请使用 sudo 运行此脚本" >&2
    exit 1
fi

BINARY=${1:-./cf-vps-sub}
ENV_FILE=${ENV_FILE:-/etc/cf-vps-sub.env}
UNIT_FILE=/etc/systemd/system/cf-vps-sub.service
SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT_DIR=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)

if [ ! -f "$BINARY" ]; then
    echo "找不到二进制文件: $BINARY" >&2
    exit 1
fi

if ! id cf-vps-sub >/dev/null 2>&1; then
    useradd --system --home-dir /var/lib/cf-vps-sub --shell /usr/sbin/nologin cf-vps-sub
fi
install -d -m 0700 -o cf-vps-sub -g cf-vps-sub /var/lib/cf-vps-sub
install -d -m 0755 /usr/local/lib/cf-vps-sub
install -m 0755 "$BINARY" /usr/local/bin/cf-vps-sub
install -m 0755 "$ROOT_DIR/deploy.sh" /usr/local/lib/cf-vps-sub/deploy.sh
install -m 0755 "$ROOT_DIR/deploy/manage.sh" /usr/local/bin/cf-vps-sub-manage
if [ -e /usr/local/bin/c ] || [ -L /usr/local/bin/c ]; then
    if [ -f /usr/local/bin/c ] && grep -Fq 'cf-vps-sub 管理菜单快捷入口' /usr/local/bin/c; then
        install -m 0755 "$ROOT_DIR/deploy/c" /usr/local/bin/c
    else
        echo "/usr/local/bin/c 已存在且不是本项目的快捷入口，未覆盖。" >&2
    fi
else
    install -m 0755 "$ROOT_DIR/deploy/c" /usr/local/bin/c
fi

if [ ! -f "$ENV_FILE" ]; then
    install -m 0600 "$ROOT_DIR/.env.example" "$ENV_FILE"
    echo "已生成 $ENV_FILE，请先设置 CF_SUB_PASSWORD 和 CF_SUB_SESSION_SECRET" >&2
    exit 2
fi

if ! grep -Eq '^CF_SUB_PASSWORD=.+' "$ENV_FILE"; then
    echo "$ENV_FILE 中的 CF_SUB_PASSWORD 不能为空" >&2
    exit 2
fi
chmod 0600 "$ENV_FILE"
install -m 0644 "$ROOT_DIR/deploy/cf-vps-sub.service" "$UNIT_FILE"

systemctl daemon-reload
systemctl enable cf-vps-sub
systemctl restart cf-vps-sub
systemctl --no-pager --full status cf-vps-sub
