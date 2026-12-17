#!/usr/bin/env bash
set -Eeuo pipefail
umask 022

readonly VERSION="2.7.1"
readonly INSTALL_DIR="/opt/easytier"
readonly CONFIG_DIR="${INSTALL_DIR}/config"
readonly UNIT_TEMPLATE="/etc/systemd/system/easytier@.service"
readonly SYMLINK_DIR="/usr/local/bin"
readonly BACKUP_ROOT="/var/backups/easytier"
readonly OFFICIAL_DOWNLOAD_BASE="https://github.com/EasyTier/EasyTier/releases/download/v${VERSION}"
readonly BIN_NAMES=(easytier-core easytier-cli easytier-web easytier-web-embed)
readonly REQUIRED_BINS=(easytier-core easytier-cli)

INSTANCE="default"
PACKAGE_PATH=""
DOWNLOAD_URL=""
NETWORK_NAME=""
NETWORK_SECRET="${EASYTIER_NETWORK_SECRET:-}"
PEER_URIS=()
WITH_TUN=0
ACCELERATED=0
ACCELERATED_PREFIX="${EASYTIER_ACCELERATED_PREFIX:-https://gh-proxy.com/}"
DRY_RUN=0

ASSET_NAME=""
ASSET_SHA256=""
RESOLVED_ARCH=""
PACKAGE_FILE=""
BIN_SRC=""

TEMP_DIR=""
BACKUP_DIR=""
SERVICE=""
CONFIG_FILE=""
CONFIG_TMP=""
CONFIG_CREATED=0
CONFIG_EXISTED=0
UNIT_CREATED=0
UNIT_TMP=""
DEPLOY_ACTIVE=0
WAS_ACTIVE=0
WAS_ENABLED=0
APT_UPDATED=0

log() {
  printf '[INFO] %s\n' "$*"
}

warn() {
  printf '[WARN] %s\n' "$*" >&2
}

die() {
  printf '[ERROR] %s\n' "$*" >&2
  exit 1
}

usage() {
  cat <<'EOF'
安装或升级 EasyTier 2.7.1 Linux 服务端（systemd）

用法：
  sudo bash install-easytier-2.7.1-linux.sh [选项]

选项：
  --instance NAME           systemd 实例名，默认 default
  --package FILE            使用本地官方 Linux ZIP，不访问 GitHub
  --url URL                 从自定义下载地址获取官方 ZIP
  --accelerated             通过 GitHub 加速镜像下载，失败或校验不符时回退官方直连
  --network-name NAME       全新安装的网络名；省略时交互询问
  --network-secret SECRET   全新安装的网络密钥；推荐交互输入或使用环境变量
  --peer URI                全新安装时添加初始 peer，可重复指定
  --with-tun                全新安装时创建 TUN/DHCP；默认不创建 TUN（中继服务端模式）
  --dry-run                 只检查环境并显示安装计划，不修改系统
  -h, --help                显示帮助

环境变量：
  EASYTIER_NETWORK_SECRET   全新安装的网络密钥；不会打印到日志
  EASYTIER_ACCELERATED_PREFIX  GitHub 加速前缀，默认 https://gh-proxy.com/

说明：
  - 已有 /opt/easytier/config/<instance>.conf 时会保留配置，仅迁移 2.7.1
    所需的 foreign_network_whitelist -> relay_network_whitelist 字段。
  - 全新安装的配置权限设为 0600；默认监听 11010/tcp+udp、11011、
    11012，并只在本机 127.0.0.1:15888 开放 easytier-cli RPC。
  - 需要 root 权限和 systemd。脚本不会自动修改防火墙或云安全组。
EOF
}

parse_args() {
  while (($# > 0)); do
    case "$1" in
      --instance)
        (($# >= 2)) || die "--instance 缺少参数"
        INSTANCE=$2
        shift 2
        ;;
      --package)
        (($# >= 2)) || die "--package 缺少参数"
        PACKAGE_PATH=$2
        shift 2
        ;;
      --url)
        (($# >= 2)) || die "--url 缺少参数"
        DOWNLOAD_URL=$2
        shift 2
        ;;
      --accelerated|--accelerate)
        ACCELERATED=1
        shift
        ;;
      --network-name)
        (($# >= 2)) || die "--network-name 缺少参数"
        NETWORK_NAME=$2
        shift 2
        ;;
      --network-secret)
        (($# >= 2)) || die "--network-secret 缺少参数"
        NETWORK_SECRET=$2
        shift 2
        ;;
      --peer)
        (($# >= 2)) || die "--peer 缺少参数"
        PEER_URIS+=("$2")
        shift 2
        ;;
      --with-tun)
        WITH_TUN=1
        shift
        ;;
      --dry-run)
        DRY_RUN=1
        shift
        ;;
      -h|--help)
        usage
        exit 0
        ;;
      *)
        die "未知参数：$1；使用 --help 查看用法"
        ;;
    esac
  done

  [[ "$INSTANCE" =~ ^[A-Za-z0-9_.-]+$ ]] || die "实例名只能包含字母、数字、点、下划线和连字符"
  [[ "$INSTANCE" != "." && "$INSTANCE" != ".." ]] || die "非法实例名：$INSTANCE"
  if [[ -n "$PACKAGE_PATH" && -n "$DOWNLOAD_URL" ]]; then
    die "--package 与 --url 不能同时使用"
  fi
  if ((ACCELERATED)) && [[ -n "$PACKAGE_PATH" || -n "$DOWNLOAD_URL" ]]; then
    die "--accelerated 不能与 --package 或 --url 同时使用"
  fi
  if ((ACCELERATED)); then
    [[ "$ACCELERATED_PREFIX" == http://* || "$ACCELERATED_PREFIX" == https://* ]] \
      || die "EASYTIER_ACCELERATED_PREFIX 必须是 http:// 或 https:// 地址"
    [[ "$ACCELERATED_PREFIX" == */ ]] || ACCELERATED_PREFIX="${ACCELERATED_PREFIX}/"
  fi
  if [[ -n "$NETWORK_NAME" && "$NETWORK_NAME" == *$'\n'* ]]; then
    die "--network-name 不能包含换行符"
  fi
  if [[ -n "$NETWORK_SECRET" && "$NETWORK_SECRET" == *$'\n'* ]]; then
    die "网络密钥不能包含换行符"
  fi
}

prompt_fresh_config_inputs() {
  if [[ -z "$NETWORK_NAME" ]]; then
    [[ -t 0 ]] || die "全新安装必须提供 --network-name（非交互模式无法询问）"
    printf '请输入 EasyTier 网络名: ' >&2
    IFS= read -r NETWORK_NAME || true
    [[ -n "$NETWORK_NAME" ]] || die "网络名不能为空"
  fi
  if [[ -z "$NETWORK_SECRET" ]]; then
    [[ -t 0 ]] || die "全新安装必须提供网络密钥（非交互模式无法询问）"
    printf '请输入 EasyTier 网络密钥（输入时不显示）: ' >&2
    IFS= read -rs NETWORK_SECRET || true
    printf '\n' >&2
    [[ -n "$NETWORK_SECRET" ]] || die "网络密钥不能为空"
  fi
  if [[ "$NETWORK_NAME" == *$'\n'* || "$NETWORK_NAME" == *$'\r'* ]]; then
    die "网络名不能包含换行符"
  fi
  if [[ "$NETWORK_SECRET" == *$'\n'* || "$NETWORK_SECRET" == *$'\r'* ]]; then
    die "网络密钥不能包含换行符"
  fi
}

resolve_asset() {
  local machine
  machine=$(uname -m)
  case "$machine" in
    x86_64|amd64)
      RESOLVED_ARCH="x86_64"
      ASSET_SHA256="8dc4f8576c7a4978c1f000630014b75ec88d172f6cb10935e72092ddd5ec7a9a"
      ;;
    aarch64|arm64)
      RESOLVED_ARCH="aarch64"
      ASSET_SHA256="7f4d78aefe7437d7f213089ac7184988665e9c4d1ff163b8ad08637c1c88bb0a"
      ;;
    armv7l|armv7)
      if [[ -e /lib/ld-linux-armhf.so.3 || -e /lib/arm-linux-gnueabihf/ld-linux-armhf.so.3 ]]; then
        RESOLVED_ARCH="armv7hf"
        ASSET_SHA256="175e5c3cdc58fc5901aad2920f62217c32fe65341ff3201a6eced6474e9d2d59"
      else
        RESOLVED_ARCH="armv7"
        ASSET_SHA256="84db12266f6256eecbf5274a298f8012cda07415226f65189292db82d6d7176b"
      fi
      ;;
    loongarch64)
      RESOLVED_ARCH="loongarch64"
      ASSET_SHA256="cce1ca324cbf87710d9dd2dcc49bb7e6513e2fff8655eb0438d5b0e824f8669c"
      ;;
    riscv64)
      RESOLVED_ARCH="riscv64"
      ASSET_SHA256="65ae7eccfd19e368aaa1919c6e670763769981fb2a4a9e58f38ea2474eb6a392"
      ;;
    ppc64le)
      RESOLVED_ARCH="ppc64le"
      ASSET_SHA256="6d97c67ca35bdbcfe39efb3badfe64b9e1c76906417edbbcbb5bbdbc48e82dc6"
      ;;
    mips)
      RESOLVED_ARCH="mips"
      ASSET_SHA256="e7af563d0db5651e0b6e4dde4217e53b79d377ac7dbd95a11f3baab838766f43"
      ;;
    mipsel)
      RESOLVED_ARCH="mipsel"
      ASSET_SHA256="48e3ca05fd2076595eb05b2cc2e68b77cc2825cd03c651c9551cc030602ec556"
      ;;
    *)
      die "暂不支持当前架构：$machine"
      ;;
  esac
  ASSET_NAME="easytier-linux-${RESOLVED_ARCH}-v${VERSION}.zip"
}

install_packages() {
  local packages=("$@")
  ((${#packages[@]} > 0)) || return 0
  log "安装缺少的依赖：${packages[*]}"
  if command -v apt-get >/dev/null 2>&1; then
    if ((APT_UPDATED == 0)); then
      DEBIAN_FRONTEND=noninteractive apt-get update
      APT_UPDATED=1
    fi
    DEBIAN_FRONTEND=noninteractive apt-get install -y "${packages[@]}"
  elif command -v dnf >/dev/null 2>&1; then
    dnf install -y "${packages[@]}"
  elif command -v yum >/dev/null 2>&1; then
    yum install -y "${packages[@]}"
  elif command -v apk >/dev/null 2>&1; then
    apk add --no-cache "${packages[@]}"
  elif command -v pacman >/dev/null 2>&1; then
    pacman -Sy --noconfirm "${packages[@]}"
  elif command -v zypper >/dev/null 2>&1; then
    zypper --non-interactive install "${packages[@]}"
  else
    die "缺少依赖：${packages[*]}，且未找到受支持的包管理器"
  fi
}

ensure_dependencies() {
  local packages=()
  command -v sha256sum >/dev/null 2>&1 || packages+=(coreutils)
  command -v unzip >/dev/null 2>&1 || packages+=(unzip)
  if [[ -z "$PACKAGE_PATH" ]] && ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    packages+=(curl ca-certificates)
  fi
  if ((${#packages[@]} > 0)); then
    install_packages "${packages[@]}"
  fi
  command -v sha256sum >/dev/null 2>&1 || die "缺少 sha256sum"
  command -v unzip >/dev/null 2>&1 || die "缺少 unzip"
  if [[ -z "$PACKAGE_PATH" ]] && ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    die "缺少 curl 或 wget"
  fi
}

download_from_url() {
  local url=$1
  local destination=$2
  if command -v curl >/dev/null 2>&1; then
    curl -fL --retry 3 --retry-delay 2 --connect-timeout 20 -o "$destination" "$url"
  else
    wget -O "$destination" "$url"
  fi
}

verify_package_file() {
  local file=$1
  local actual
  actual=$(sha256sum "$file")
  actual=${actual%% *}
  if [[ "$actual" != "$ASSET_SHA256" ]]; then
    warn "ZIP SHA-256 校验失败：期望 ${ASSET_SHA256}，实际 ${actual}"
    return 1
  fi
  log "SHA-256 校验通过：${actual}"
}

acquire_package() {
  if [[ -n "$PACKAGE_PATH" ]]; then
    [[ -f "$PACKAGE_PATH" ]] || die "离线包不存在：$PACKAGE_PATH"
    PACKAGE_FILE=$PACKAGE_PATH
    verify_package_file "$PACKAGE_FILE" || die "离线包校验失败"
    return
  fi

  local official_url="${OFFICIAL_DOWNLOAD_BASE}/${ASSET_NAME}"
  local -a urls=()
  local -a labels=()
  if [[ -n "$DOWNLOAD_URL" ]]; then
    urls+=("$DOWNLOAD_URL")
    labels+=("自定义地址")
  elif ((ACCELERATED)); then
    urls+=("${ACCELERATED_PREFIX}${official_url}")
    labels+=("加速通道")
    urls+=("$official_url")
    labels+=("官方直连回退")
  else
    urls+=("$official_url")
    labels+=("官方直连")
  fi

  PACKAGE_FILE="${TEMP_DIR}/${ASSET_NAME}"
  local index url label
  for index in "${!urls[@]}"; do
    url=${urls[$index]}
    label=${labels[$index]}
    rm -f "$PACKAGE_FILE"
    log "下载（${label}）：${url}"
    if download_from_url "$url" "$PACKAGE_FILE" && verify_package_file "$PACKAGE_FILE"; then
      return
    fi
    rm -f "$PACKAGE_FILE"
    if ((index + 1 < ${#urls[@]})); then
      warn "${label}不可用，切换到下一个下载方式"
    fi
  done
  die "所有下载方式均失败或未通过 SHA-256 校验"
}

extract_package() {
  local extract_dir="${TEMP_DIR}/extract"
  local core_path
  mkdir -p "$extract_dir"
  unzip -q "$PACKAGE_FILE" -d "$extract_dir"
  core_path=$(find "$extract_dir" -maxdepth 3 -type f -name easytier-core -print -quit)
  [[ -n "$core_path" ]] || die "压缩包中未找到 easytier-core"
  BIN_SRC=$(dirname "$core_path")

  local bin
  for bin in "${REQUIRED_BINS[@]}"; do
    [[ -f "${BIN_SRC}/${bin}" ]] || die "压缩包中未找到 ${bin}"
    chmod +x "${BIN_SRC}/${bin}"
  done
  for bin in "${BIN_NAMES[@]}"; do
    if [[ -f "${BIN_SRC}/${bin}" ]]; then
      chmod +x "${BIN_SRC}/${bin}"
    fi
  done

  local version_output
  version_output=$("${BIN_SRC}/easytier-core" --version)
  [[ "$version_output" == *" ${VERSION}-"* ]] || die "内核版本不匹配：${version_output}"
}

toml_escape() {
  printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'
}

write_fresh_config() {
  local destination=$1
  local escaped_instance escaped_name escaped_secret escaped_peer
  local dhcp="false"
  local no_tun="true"
  if ((WITH_TUN)); then
    dhcp="true"
    no_tun="false"
  fi
  escaped_instance=$(toml_escape "$INSTANCE")
  escaped_name=$(toml_escape "$NETWORK_NAME")
  escaped_secret=$(toml_escape "$NETWORK_SECRET")

  {
    printf 'instance_name = "%s"\n' "$escaped_instance"
    printf 'dhcp = %s\n' "$dhcp"
    cat <<'EOF'
listeners = [
    "tcp://0.0.0.0:11010",
    "udp://0.0.0.0:11010",
    "wg://0.0.0.0:11011",
    "ws://0.0.0.0:11011/",
    "wss://0.0.0.0:11012/",
]
exit_nodes = []
rpc_portal = "127.0.0.1:15888"

EOF
    local peer
    for peer in "${PEER_URIS[@]}"; do
      escaped_peer=$(toml_escape "$peer")
      printf '[[peer]]\nuri = "%s"\n\n' "$escaped_peer"
    done
    printf '[network_identity]\nnetwork_name = "%s"\nnetwork_secret = "%s"\n\n' "$escaped_name" "$escaped_secret"
    printf '[flags]\n'
    printf 'default_protocol = "udp"\n'
    printf 'dev_name = ""\n'
    printf 'enable_encryption = true\n'
    printf 'enable_ipv6 = true\n'
    printf 'mtu = 1380\n'
    printf 'latency_first = false\n'
    printf 'enable_exit_node = false\n'
    printf 'no_tun = %s\n' "$no_tun"
    printf 'use_smoltcp = false\n'
    printf 'relay_network_whitelist = "*"\n'
    printf 'disable_p2p = false\n'
    printf 'p2p_only = false\n'
    printf 'relay_all_peer_rpc = false\n'
    printf 'disable_tcp_hole_punching = false\n'
    printf 'disable_udp_hole_punching = false\n'
  } > "$destination"
  chown root:root "$destination"
  chmod 0600 "$destination"
}

migrate_config_file() {
  local source=$1
  local destination=$2
  sed -E 's/^([[:space:]]*)foreign_network_whitelist([[:space:]]*)=/\1relay_network_whitelist\2=/' \
    "$source" > "$destination"
  chown root:root "$destination"
  chmod 0600 "$destination"
}

prepare_config() {
  local candidate="${CONFIG_DIR}/.${INSTANCE}.conf.new-$$"
  if [[ -f "$CONFIG_FILE" ]]; then
    CONFIG_EXISTED=1
    if grep -qE '^[[:space:]]*foreign_network_whitelist[[:space:]]*=' "$CONFIG_FILE"; then
      if grep -qE '^[[:space:]]*relay_network_whitelist[[:space:]]*=' "$CONFIG_FILE"; then
        die "配置同时包含 foreign_network_whitelist 与 relay_network_whitelist，请先人工处理"
      fi
      migrate_config_file "$CONFIG_FILE" "$candidate"
      CONFIG_TMP=$candidate
    fi
    return
  fi

  [[ -n "$NETWORK_NAME" ]] || die "全新安装必须提供 --network-name"
  [[ -n "$NETWORK_SECRET" ]] || die "全新安装必须通过 EASYTIER_NETWORK_SECRET 或 --network-secret 提供网络密钥"
  write_fresh_config "$candidate"
  CONFIG_TMP=$candidate
  CONFIG_CREATED=1
}

backup_existing() {
  if [[ ! -d "$INSTALL_DIR" && ! -f "$UNIT_TEMPLATE" ]]; then
    log "未发现已有安装，按全新安装处理"
    return
  fi

  mkdir -p "$BACKUP_ROOT"
  BACKUP_DIR="${BACKUP_ROOT}/pre-${VERSION}-$(date -u +%Y%m%dT%H%M%SZ)-$$"
  mkdir -p "$BACKUP_DIR"
  if [[ -d "$INSTALL_DIR" ]]; then
    cp -a "$INSTALL_DIR" "$BACKUP_DIR/"
  fi
  if [[ -f "$UNIT_TEMPLATE" ]]; then
    mkdir -p "${BACKUP_DIR}/systemd"
    cp -a "$UNIT_TEMPLATE" "${BACKUP_DIR}/systemd/"
  fi
  log "已备份现有安装到：${BACKUP_DIR}"
}

rollback() {
  set +e
  warn "安装或健康检查失败，开始回滚"
  systemctl stop "$SERVICE" >/dev/null 2>&1
  if [[ -n "$CONFIG_TMP" ]]; then
    rm -f "$CONFIG_TMP"
  fi
  if [[ -n "$UNIT_TMP" ]]; then
    rm -f "$UNIT_TMP"
  fi
  if [[ -n "$BACKUP_DIR" ]]; then
    if [[ -d "${BACKUP_DIR}/easytier" ]]; then
      local rollback_file
      local bin
      for bin in "${BIN_NAMES[@]}"; do
        rollback_file="${BACKUP_DIR}/easytier/${bin}"
        if [[ -f "$rollback_file" ]]; then
          install -o root -g root -m 0755 "$rollback_file" "${INSTALL_DIR}/.${bin}.rollback-$$"
          mv -f "${INSTALL_DIR}/.${bin}.rollback-$$" "${INSTALL_DIR}/${bin}"
        fi
      done
      rm -f "${INSTALL_DIR}"/.easytier-*.new-*
      if ((CONFIG_EXISTED)) && [[ -f "${BACKUP_DIR}/easytier/config/${INSTANCE}.conf" ]]; then
        install -o root -g root -m 0600 \
          "${BACKUP_DIR}/easytier/config/${INSTANCE}.conf" \
          "${CONFIG_DIR}/.${INSTANCE}.conf.rollback-$$"
        mv -f "${CONFIG_DIR}/.${INSTANCE}.conf.rollback-$$" "$CONFIG_FILE"
      fi
    fi
    if ((CONFIG_CREATED)); then
      rm -f "$CONFIG_FILE"
    fi
    if [[ -f "${BACKUP_DIR}/systemd/easytier@.service" ]]; then
      cp -a "${BACKUP_DIR}/systemd/easytier@.service" "$UNIT_TEMPLATE"
    elif ((UNIT_CREATED)); then
      rm -f "$UNIT_TEMPLATE"
    fi
    systemctl daemon-reload >/dev/null 2>&1
    if ((WAS_ENABLED)); then
      systemctl enable "$SERVICE" >/dev/null 2>&1
    else
      systemctl disable "$SERVICE" >/dev/null 2>&1
    fi
    if ((WAS_ACTIVE)); then
      systemctl start "$SERVICE" >/dev/null 2>&1
    fi
    log "已回滚到安装前状态；备份保留在：${BACKUP_DIR}"
  else
    rm -rf -- "$INSTALL_DIR"
    local bin
    for bin in "${BIN_NAMES[@]}"; do
      rm -f "${SYMLINK_DIR}/${bin}"
    done
    if ((UNIT_CREATED)); then
      rm -f "$UNIT_TEMPLATE"
    fi
    systemctl daemon-reload >/dev/null 2>&1
    systemctl disable "$SERVICE" >/dev/null 2>&1
    log "全新安装已撤销，服务已禁用"
  fi
}

cleanup() {
  local rc=$?
  if ((rc != 0 && DEPLOY_ACTIVE == 1)); then
    rollback
  fi
  if [[ -n "$TEMP_DIR" && -d "$TEMP_DIR" ]]; then
    rm -rf -- "$TEMP_DIR"
  fi
  exit "$rc"
}

show_failure_logs() {
  warn "服务未能保持运行，最近日志如下："
  journalctl -u "$SERVICE" -n 80 --no-pager >&2 || true
}

write_unit_template() {
  local destination=$1
  cat > "$destination" <<'EOF'
[Unit]
Description=EasyTier Service (%i)
Documentation=https://github.com/EasyTier/EasyTier
Wants=network-online.target
After=network-online.target
StartLimitIntervalSec=0

[Service]
Type=simple
WorkingDirectory=/opt/easytier
ExecStart=/opt/easytier/easytier-core -c /opt/easytier/config/%i.conf
Restart=always
RestartSec=1s
LimitNOFILE=1048576

[Install]
WantedBy=multi-user.target
EOF
  chown root:root "$destination"
  chmod 0644 "$destination"
}

link_binary() {
  local bin=$1
  ln -sfn "${INSTALL_DIR}/${bin}" "${SYMLINK_DIR}/${bin}"
  if [[ -L "/usr/sbin/${bin}" ]]; then
    ln -sfn "${INSTALL_DIR}/${bin}" "/usr/sbin/${bin}"
  fi
}

check_health() {
  local attempt
  for attempt in $(seq 1 20); do
    if systemctl is-active --quiet "$SERVICE"; then
      break
    fi
    sleep 1
  done
  if ! systemctl is-active --quiet "$SERVICE"; then
    show_failure_logs
    return 1
  fi
  sleep 3
  if ! systemctl is-active --quiet "$SERVICE"; then
    show_failure_logs
    return 1
  fi
  local restarts
  restarts=$(systemctl show -p NRestarts --value "$SERVICE")
  if [[ "$restarts" != "0" ]]; then
    show_failure_logs
    return 1
  fi
}

main() {
  parse_args "$@"
  [[ ${EUID:-$(id -u)} -eq 0 ]] || die "请使用 root 或 sudo 运行本脚本"
  command -v systemctl >/dev/null 2>&1 || die "未找到 systemctl"
  [[ -d /run/systemd/system ]] || die "当前系统未运行 systemd"

  resolve_asset
  SERVICE="easytier@${INSTANCE}.service"
  CONFIG_FILE="${CONFIG_DIR}/${INSTANCE}.conf"

  if ((DRY_RUN)); then
    log "架构：${RESOLVED_ARCH}；压缩包：${ASSET_NAME}"
    log "预期 SHA-256：${ASSET_SHA256}"
    log "安装目录：${INSTALL_DIR}"
    log "服务：${SERVICE}"
    log "配置：${CONFIG_FILE}（已存在则保留并迁移兼容字段）"
    if [[ -n "$PACKAGE_PATH" ]]; then
      log "下载方式：本地包 ${PACKAGE_PATH}"
    elif [[ -n "$DOWNLOAD_URL" ]]; then
      log "下载方式：自定义地址 ${DOWNLOAD_URL}"
    elif ((ACCELERATED)); then
      log "下载方式：加速通道，失败时回退官方直连"
    else
      log "下载方式：官方 GitHub"
    fi
    if [[ -f "$CONFIG_FILE" ]]; then
      log "配置处理：保留现有配置"
    else
      [[ -n "$NETWORK_NAME" && -n "$NETWORK_SECRET" ]] || die "全新安装需要 --network-name 与网络密钥"
      if ((WITH_TUN)); then
        log "配置处理：生成新配置（no_tun=false，创建 TUN/DHCP）"
      else
        log "配置处理：生成新配置（no_tun=true，中继服务端模式）"
      fi
    fi
    log "dry-run 完成，未修改系统"
    exit 0
  fi

  if [[ ! -f "$CONFIG_FILE" ]]; then
    prompt_fresh_config_inputs
  fi

  ensure_dependencies
  TEMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/easytier-install.XXXXXX")
  trap cleanup EXIT

  acquire_package
  extract_package

  if [[ -f "$CONFIG_FILE" ]]; then
    log "发现现有配置：${CONFIG_FILE}"
  fi

  if systemctl is-active --quiet "$SERVICE"; then
    WAS_ACTIVE=1
  fi
  if systemctl is-enabled --quiet "$SERVICE" 2>/dev/null; then
    WAS_ENABLED=1
  fi

  backup_existing
  DEPLOY_ACTIVE=1

  mkdir -p "$INSTALL_DIR" "$CONFIG_DIR" "$SYMLINK_DIR"
  chmod 0755 "$INSTALL_DIR" "$CONFIG_DIR"

  local bin
  local staged_bins=()
  for bin in "${BIN_NAMES[@]}"; do
    if [[ -f "${BIN_SRC}/${bin}" ]]; then
      install -o root -g root -m 0755 "${BIN_SRC}/${bin}" "${INSTALL_DIR}/.${bin}.new-$$"
      staged_bins+=("$bin")
    fi
  done

  prepare_config

  if [[ ! -f "$UNIT_TEMPLATE" ]]; then
    UNIT_TMP="/etc/systemd/system/.easytier@.service.new-$$"
    write_unit_template "$UNIT_TMP"
    UNIT_CREATED=1
  else
    log "保留现有 systemd unit：${UNIT_TEMPLATE}"
  fi

  systemctl stop "$SERVICE" >/dev/null 2>&1 || true

  for bin in "${staged_bins[@]}"; do
    mv -f "${INSTALL_DIR}/.${bin}.new-$$" "${INSTALL_DIR}/${bin}"
    link_binary "$bin"
  done

  if [[ -n "$CONFIG_TMP" ]]; then
    mv -f "$CONFIG_TMP" "$CONFIG_FILE"
    CONFIG_TMP=""
  fi
  chown root:root "$CONFIG_FILE"
  chmod 0600 "$CONFIG_FILE"

  if [[ -n "$UNIT_TMP" ]]; then
    mv -f "$UNIT_TMP" "$UNIT_TEMPLATE"
    UNIT_TMP=""
  fi

  systemctl daemon-reload
  systemctl enable "$SERVICE" >/dev/null
  if ! systemctl restart "$SERVICE"; then
    show_failure_logs
    exit 1
  fi
  check_health

  local installed_version
  installed_version=$("${INSTALL_DIR}/easytier-core" --version)
  "${INSTALL_DIR}/easytier-cli" --version >/dev/null
  DEPLOY_ACTIVE=0

  log "EasyTier ${VERSION} 服务端安装完成"
  log "服务状态：$(systemctl is-active "$SERVICE")；开机启动：$(systemctl is-enabled "$SERVICE")"
  log "内核版本：${installed_version}"
  log "配置文件：${CONFIG_FILE}"
  if [[ -n "$BACKUP_DIR" ]]; then
    log "升级前备份：${BACKUP_DIR}"
  fi
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  main "$@"
fi
