#!/usr/bin/env bash
# cordtui 一键安装脚本（支持系统级 systemd 与单用户模式，自动兼容新旧 glibc 环境）

set -euo pipefail

# ---------------------------------------------------------------------------
# 全局常量与默认值
# ---------------------------------------------------------------------------
CORDTUI_REPO="${CORDTUI_REPO:-Hero2633/cordtui}"
CONCORD_REPO="${CONCORD_REPO:-concord-net/concord}"
ALPINE_BRANCH="${ALPINE_BRANCH:-v3.21}"
ALPINE_MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
MIN_CONCORD_GNU_GLIBC="2.39"

MODE=""
BACKEND_MODE="rest"
CORDTUI_VERSION=""
CONCORD_VERSION=""
CORDTUI_BIN=""
CORDD_BIN=""
FROM_SOURCE=0
SKIP_CONCORD=0
SKIP_SYSTEMD=0
DRY_RUN=0

TMP_DIR=""
SCRIPT_DIR=""
REPO_ROOT=""

# ---------------------------------------------------------------------------
# 日志与清理工具
# ---------------------------------------------------------------------------
cleanup() {
  if [[ -n "${TMP_DIR:-}" && -d "${TMP_DIR}" ]]; then
    rm -rf "${TMP_DIR}"
  fi
}
trap cleanup EXIT

log_info() {
  printf '[INFO] %s\n' "$*"
}

log_warn() {
  printf '[WARN] %s\n' "$*" >&2
}

log_err() {
  printf '[ERROR] %s\n' "$*" >&2
}

die() {
  log_err "$*"
  exit 1
}

run_cmd() {
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    printf '[DRY-RUN]'
    printf ' %q' "$@"
    printf '\n'
    return 0
  fi
  "$@"
}

# ---------------------------------------------------------------------------
# 帮助文档与参数解析
# ---------------------------------------------------------------------------
usage() {
  cat <<'EOF'
用法: install.sh [选项]

一键安装上游 concord 内核、cordtui 客户端、目录与安全默认配置及 systemd 服务。

选项:
  --mode <system|user>       部署模式：
                               system - 系统级安装（/usr/local/bin、/etc/cordtui、systemd；需 root/sudo）
                               user   - 单用户安装（$HOME/.local/bin、$XDG_CONFIG_HOME/cordtui）
                             默认：root/sudo 环境下自动选择 system；非 root 时需指定 --mode user 或使用 sudo。
  --backend <rest|daemon>    后端运行模式：
                               rest   - 路线 1 独立模式（concord.service + 本机 REST/WS，默认）
                               daemon - 路线 2 守护进程模式（cordd.service + 原生 IPC / Unix Socket）
  --cordtui-version <tag>    指定 cordtui GitHub Release 版本号（默认自动获取最新 Release）
  --concord-version <tag>    指定 concord GitHub Release 版本号（默认自动获取最新 Release）
  --cordtui-bin <path>       直接安装本地已有 cordtui 可执行文件（适用于离线或未发版环境）
  --cordd-bin <path>         可选，直接安装本地已有 cordd 守护进程可执行文件
  --from-source              在本地仓库目录执行 cargo build --release 构建安装 cordtui（及 cordd）
  --skip-concord             跳过上游 concord 内核安装
  --skip-systemd             跳过 systemd unit 文件安装（仅 system 模式生效）
  --dry-run                  演练模式：仅打印将执行的操作，不修改系统文件
  -h, --help                 显示本帮助信息

环境变量:
  CORDTUI_REPO               cordtui GitHub 仓库（默认: Hero2633/cordtui）
  CONCORD_REPO               concord GitHub 仓库（默认: concord-net/concord）
  GITHUB_TOKEN               可选，用于提高 GitHub API 匿名请求限额

示例:
  # 系统级一键安装（推荐 Linux Server）
  sudo ./scripts/install.sh

  # 单用户模式安装
  ./scripts/install.sh --mode user

  # 本地仓库源码构建安装
  sudo ./scripts/install.sh --from-source

  # 演练系统级安装流程（不修改系统）
  ./scripts/install.sh --mode system --dry-run
EOF
}

parse_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --mode)
        [[ $# -ge 2 ]] || die "参数 --mode 缺少取值（需为 system 或 user）"
        MODE="$2"
        shift 2
        ;;
      --mode=*)
        MODE="${1#*=}"
        shift
        ;;
      --backend)
        [[ $# -ge 2 ]] || die "参数 --backend 缺少取值（需为 rest 或 daemon）"
        BACKEND_MODE="$2"
        shift 2
        ;;
      --backend=*)
        BACKEND_MODE="${1#*=}"
        shift
        ;;
      --cordtui-version)
        [[ $# -ge 2 ]] || die "参数 --cordtui-version 缺少版本号"
        CORDTUI_VERSION="$2"
        shift 2
        ;;
      --cordtui-version=*)
        CORDTUI_VERSION="${1#*=}"
        shift
        ;;
      --concord-version)
        [[ $# -ge 2 ]] || die "参数 --concord-version 缺少版本号"
        CONCORD_VERSION="$2"
        shift 2
        ;;
      --concord-version=*)
        CONCORD_VERSION="${1#*=}"
        shift
        ;;
      --cordtui-bin)
        [[ $# -ge 2 ]] || die "参数 --cordtui-bin 缺少文件路径"
        CORDTUI_BIN="$2"
        shift 2
        ;;
      --cordtui-bin=*)
        CORDTUI_BIN="${1#*=}"
        shift
        ;;
      --cordd-bin)
        [[ $# -ge 2 ]] || die "参数 --cordd-bin 缺少文件路径"
        CORDD_BIN="$2"
        shift 2
        ;;
      --cordd-bin=*)
        CORDD_BIN="${1#*=}"
        shift
        ;;
      --from-source)
        FROM_SOURCE=1
        shift
        ;;
      --skip-concord)
        SKIP_CONCORD=1
        shift
        ;;
      --skip-systemd)
        SKIP_SYSTEMD=1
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
        die "未知参数: $1（使用 --help 查看用法）"
        ;;
    esac
  done
}

# ---------------------------------------------------------------------------
# 环境与系统探测
# ---------------------------------------------------------------------------
detect_repo_root() {
  local candidate=""
  # 当通过 `curl ... | bash` 执行时 BASH_SOURCE 可能为空
  if [[ -n "${BASH_SOURCE[0]:-}" && -f "${BASH_SOURCE[0]}" ]]; then
    SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
    candidate="$(cd "${SCRIPT_DIR}/.." && pwd)"
    if [[ -f "${candidate}/Cargo.toml" && -d "${candidate}/crates/app" ]]; then
      REPO_ROOT="${candidate}"
      return 0
    fi
  fi

  if [[ -f "${PWD}/Cargo.toml" && -d "${PWD}/crates/app" ]]; then
    REPO_ROOT="${PWD}"
  fi
}

resolve_mode() {
  if [[ -z "${MODE}" ]]; then
    if [[ "${EUID}" -eq 0 ]]; then
      MODE="system"
    else
      die "当前为非 root 用户：如需系统级部署请使用 sudo 运行，或传入 --mode user 进行单用户安装。"
    fi
  fi

  case "${MODE}" in
    system|user) ;;
    *) die "不支持的 --mode 取值 '${MODE}'，仅支持 system 或 user。" ;;
  esac

  case "${BACKEND_MODE}" in
    rest|daemon) ;;
    *) die "不支持的 --backend 取值 '${BACKEND_MODE}'，仅支持 rest 或 daemon。" ;;
  esac

  if [[ "${MODE}" == "system" && "${EUID}" -ne 0 && "${DRY_RUN}" -eq 0 ]]; then
    die "system 模式需要 root 权限，请使用 sudo 重新运行（或传入 --mode user 进行单用户安装）。"
  fi
}

detect_arch() {
  local os arch
  os="$(uname -s)"
  [[ "${os}" == "Linux" ]] || die "当前系统为 ${os}，本脚本仅支持 Linux。"

  arch="$(uname -m)"
  case "${arch}" in
    x86_64|amd64) ARCH="x86_64" ;;
    aarch64|arm64) ARCH="aarch64" ;;
    *) die "暂不支持的 CPU 架构: ${arch}（仅支持 x86_64 与 aarch64）。" ;;
  esac
}

require_cmd() {
  local cmd="$1"
  command -v "${cmd}" >/dev/null 2>&1 || die "缺少必需命令 '${cmd}'，请先安装后重试。"
}

# 解析宿主机 glibc 版本；若为 musl 发行版或未检测到则返回空字符串
detect_glibc_version() {
  local line ver=""
  if ! command -v ldd >/dev/null 2>&1; then
    printf ''
    return 0
  fi
  line="$(ldd --version 2>&1 | head -n 1 || true)"
  if printf '%s' "${line}" | grep -qiE 'glibc|gnu libc'; then
    ver="$(printf '%s' "${line}" | grep -oE '[0-9]+\.[0-9]+' | tail -n 1 || true)"
  fi
  printf '%s' "${ver}"
}

# 判断版本号 $1 >= $2（major.minor 格式）
version_ge() {
  local a="$1" b="$2"
  local a_maj a_min b_maj b_min
  [[ -n "${a}" && -n "${b}" ]] || return 1
  a_maj="${a%%.*}"
  a_min="${a#*.}"
  a_min="${a_min%%.*}"
  b_maj="${b%%.*}"
  b_min="${b#*.}"
  b_min="${b_min%%.*}"
  if (( 10#${a_maj} > 10#${b_maj} )); then
    return 0
  elif (( 10#${a_maj} == 10#${b_maj} && 10#${a_min} >= 10#${b_min} )); then
    return 0
  fi
  return 1
}

url_encode_tag() {
  local raw="$1"
  raw="${raw//%/%25}"
  raw="${raw//+/%2B}"
  raw="${raw// /%20}"
  printf '%s' "${raw}"
}

curl_github_api() {
  local url="$1"
  local -a args=(
    -fsSL
    --retry 3
    --retry-delay 1
    -H "Accept: application/vnd.github+json"
    -H "User-Agent: cordtui-installer"
  )
  if [[ -n "${GITHUB_TOKEN:-}" ]]; then
    args+=(-H "Authorization: Bearer ${GITHUB_TOKEN}")
  fi
  curl "${args[@]}" "${url}"
}

curl_download() {
  local url="$1"
  local dest="$2"
  curl -fsSL --connect-timeout 15 --retry 3 --retry-delay 2 -A "cordtui-installer" "${url}" -o "${dest}"
}

# 从 GitHub Release JSON 中提取 tag_name（零外部 JSON 工具依赖）
json_extract_tag_name() {
  local json_file="$1"
  grep -m1 -oE '"tag_name"[[:space:]]*:[[:space:]]*"[^"]+"' "${json_file}" \
    | sed -E 's/^"tag_name"[[:space:]]*:[[:space:]]*"([^"]+)"$/\1/'
}

# 从 GitHub Release JSON 中按资产名后缀或精确名提取 browser_download_url
json_find_asset_url() {
  local json_file="$1"
  local pattern="$2"
  grep -oE '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]+"' "${json_file}" \
    | sed -E 's/^"browser_download_url"[[:space:]]*:[[:space:]]*"([^"]+)"$/\1/' \
    | grep -E "${pattern}" \
    | head -n 1 || true
}

# 从 SHA256SUMS 中按正则查找匹配的资产文件名（第二列）
sums_find_asset_name() {
  local sums_file="$1"
  local pattern="$2"
  awk '{
    fname=$2
    sub(/^\*/, "", fname)
    sub(/^\.\//, "", fname)
    print fname
  }' "${sums_file}" | grep -E "${pattern}" | head -n 1 || true
}

# 解析 GitHub Release 资产（优先 API；遇匿名 403 限流自动回退 releases/latest 302 重定向 + SHA256SUMS 索引）
# 输出变量：REL_TAG / REL_GNU_URL / REL_MUSL_URL / REL_SUMS_URL / REL_SUMS_FILE
resolve_github_release() {
  local repo="$1"
  local wanted_ver="$2"
  local prefix="$3"
  local label="$4"

  REL_TAG=""
  REL_GNU_URL=""
  REL_MUSL_URL=""
  REL_SUMS_URL=""
  REL_SUMS_FILE=""

  local api_url
  if [[ -n "${wanted_ver}" ]]; then
    api_url="https://api.github.com/repos/${repo}/releases/tags/$(url_encode_tag "${wanted_ver}")"
  else
    api_url="https://api.github.com/repos/${repo}/releases/latest"
  fi

  local release_json="${TMP_DIR}/${label}_release.json"
  if curl_github_api "${api_url}" > "${release_json}" 2>/dev/null; then
    REL_TAG="$(json_extract_tag_name "${release_json}")"
    if [[ -n "${REL_TAG}" ]]; then
      REL_GNU_URL="$(json_find_asset_url "${release_json}" "/${prefix}-[^/]+-${ARCH}-unknown-linux-gnu\.tar\.gz$")"
      REL_MUSL_URL="$(json_find_asset_url "${release_json}" "/${prefix}-[^/]+-${ARCH}-unknown-linux-musl\.tar\.gz$")"
      REL_SUMS_URL="$(json_find_asset_url "${release_json}" "/SHA256SUMS$")"
      if [[ -n "${REL_SUMS_URL}" ]]; then
        REL_SUMS_FILE="${TMP_DIR}/${label}_SHA256SUMS"
        curl_download "${REL_SUMS_URL}" "${REL_SUMS_FILE}" || REL_SUMS_FILE=""
      fi
      return 0
    fi
  fi

  # API 不可用（例如匿名 403 限流）时，回退到 Web 302 重定向解析 tag，避免依赖 API 配额
  if [[ -n "${wanted_ver}" ]]; then
    REL_TAG="${wanted_ver}"
  else
    local eff_url=""
    eff_url="$(curl -fsSL --retry 3 --retry-delay 1 -A "cordtui-installer" -o /dev/null -w '%{url_effective}' "https://github.com/${repo}/releases/latest" 2>/dev/null || true)"
    if [[ "${eff_url}" != *"/releases/tag/"* ]]; then
      return 1
    fi
    REL_TAG="${eff_url##*/releases/tag/}"
    REL_TAG="${REL_TAG//%2B/+}"
    REL_TAG="${REL_TAG//%2b/+}"
  fi

  local enc_tag base_url sums_tmp gnu_name musl_name
  enc_tag="$(url_encode_tag "${REL_TAG}")"
  base_url="https://github.com/${repo}/releases/download/${enc_tag}"
  sums_tmp="${TMP_DIR}/${label}_SHA256SUMS"

  if curl_download "${base_url}/SHA256SUMS" "${sums_tmp}" 2>/dev/null; then
    REL_SUMS_URL="${base_url}/SHA256SUMS"
    REL_SUMS_FILE="${sums_tmp}"
    gnu_name="$(sums_find_asset_name "${sums_tmp}" "^${prefix}-.+-${ARCH}-unknown-linux-gnu\.tar\.gz$")"
    musl_name="$(sums_find_asset_name "${sums_tmp}" "^${prefix}-.+-${ARCH}-unknown-linux-musl\.tar\.gz$")"
    [[ -n "${gnu_name}" ]] && REL_GNU_URL="${base_url}/${gnu_name}"
    [[ -n "${musl_name}" ]] && REL_MUSL_URL="${base_url}/${musl_name}"
  else
    # 未提供 SHA256SUMS 时按标准命名构造下载地址（将 tag 中的 '+' 兼容替换为 '.' 仅用于 concord 惯例）
    local file_ver="${REL_TAG}"
    if [[ "${prefix}" == "concord" ]]; then
      file_ver="${REL_TAG//+/.}"
    fi
    REL_GNU_URL="${base_url}/${prefix}-${file_ver}-${ARCH}-unknown-linux-gnu.tar.gz"
    REL_MUSL_URL="${base_url}/${prefix}-${file_ver}-${ARCH}-unknown-linux-musl.tar.gz"
  fi

  return 0
}

verify_sha256() {
  local file_path="$1"
  local asset_name="$2"
  local sums_file="$3"
  local expected actual

  expected="$(awk -v name="${asset_name}" '
    {
      fname=$2
      sub(/^\*/, "", fname)
      sub(/^\.\//, "", fname)
      if (fname == name) { print $1; exit }
    }
  ' "${sums_file}")"

  [[ -n "${expected}" ]] || die "SHA256SUMS 中未找到文件 '${asset_name}' 的校验记录，已中止安装。"

  actual="$(sha256sum "${file_path}" | awk '{print $1}')"
  if [[ "${actual}" != "${expected}" ]]; then
    die "文件 '${asset_name}' SHA256 校验失败！预期: ${expected}，实际: ${actual}"
  fi
  log_info "SHA256 校验通过: ${asset_name}"
}

generate_secret() {
  if command -v openssl >/dev/null 2>&1; then
    openssl rand -hex 16
  elif [[ -r /dev/urandom ]]; then
    od -An -tx1 -N16 /dev/urandom | tr -d ' \n'
  else
    die "无法生成随机密钥：未找到 openssl 且 /dev/urandom 不可读。"
  fi
}

# ---------------------------------------------------------------------------
# 步骤 1：配置部署路径
# ---------------------------------------------------------------------------
init_paths() {
  if [[ "${MODE}" == "system" ]]; then
    BIN_DIR="/usr/local/bin"
    CONCORD_ROOT="/opt/concord"
    CONFIG_DIR="/etc/cordtui"
    STATE_DIR="/var/lib/cordtui"
    APP_TOML="${CONFIG_DIR}/app.toml"
    OVERRIDES_YAML="${CONFIG_DIR}/overrides.yaml"
    SYSTEMD_DIR="/etc/systemd/system"
  else
    local xdg_cfg="${XDG_CONFIG_HOME:-${HOME}/.config}"
    local xdg_state="${XDG_STATE_HOME:-${HOME}/.local/state}"
    local xdg_data="${XDG_DATA_HOME:-${HOME}/.local/share}"
    BIN_DIR="${HOME}/.local/bin"
    CONCORD_ROOT="${xdg_data}/cordtui/concord"
    CONFIG_DIR="${xdg_cfg}/cordtui"
    STATE_DIR="${xdg_state}/cordtui"
    APP_TOML="${CONFIG_DIR}/app.toml"
    OVERRIDES_YAML="${CONFIG_DIR}/overrides.yaml"
    SYSTEMD_DIR=""
  fi
  CONCORD_BIN_DIR="${CONCORD_ROOT}/bin"
  CONCORD_LIB_DIR="${CONCORD_ROOT}/lib"
  CONCORD_ENTRY="${BIN_DIR}/concord"
  CORDTUI_ENTRY="${BIN_DIR}/cordtui"
  CORDD_ENTRY="${BIN_DIR}/cordd"
  if [[ "${MODE}" == "system" ]]; then
    DAEMON_SOCKET="/run/cordtui/ctl.sock"
  elif [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
    DAEMON_SOCKET="${XDG_RUNTIME_DIR}/cordtui/ctl.sock"
  else
    DAEMON_SOCKET="${CONFIG_DIR}/ctl.sock"
  fi
}

# ---------------------------------------------------------------------------
# 步骤 2：安装上游 concord 内核（含新旧 glibc 自动兼容）
# ---------------------------------------------------------------------------
install_alpine_musl_runtime() {
  local index_url="${ALPINE_MIRROR}/${ALPINE_BRANCH}/main/${ARCH}/APKINDEX.tar.gz"
  local index_tar="${TMP_DIR}/APKINDEX.tar.gz"
  local index_txt="${TMP_DIR}/APKINDEX"
  local extract_root="${TMP_DIR}/alpine_extract"
  local -a pkgs=()
  local pkg apk_url apk_file

  log_info "正在从 Alpine ${ALPINE_BRANCH}（${ARCH}）下载独立 musl 运行库（零系统库污染）..."
  curl_download "${index_url}" "${index_tar}"
  tar -xzf "${index_tar}" -C "${TMP_DIR}" APKINDEX

  while IFS= read -r pkg; do
    [[ -n "${pkg}" ]] && pkgs+=("${pkg}")
  done < <(awk '
    /^P:/ { p=substr($0, 3) }
    /^V:/ { v=substr($0, 3) }
    /^$/ {
      if (p == "musl" || p == "libgcc" || p == "libstdc++") {
        print p "-" v ".apk"
      }
      p=""; v=""
    }
    END {
      if (p == "musl" || p == "libgcc" || p == "libstdc++") {
        print p "-" v ".apk"
      }
    }
  ' "${index_txt}")

  [[ "${#pkgs[@]}" -eq 3 ]] || die "未能从 Alpine ${ALPINE_BRANCH} 索引解析完整的 musl/libgcc/libstdc++ 包名（仅找到 ${#pkgs[@]} 个）。"

  mkdir -p "${extract_root}" "${CONCORD_LIB_DIR}"
  rm -rf "${CONCORD_LIB_DIR:?}"/*

  for pkg in "${pkgs[@]}"; do
    apk_url="${ALPINE_MIRROR}/${ALPINE_BRANCH}/main/${ARCH}/${pkg}"
    apk_file="${TMP_DIR}/${pkg}"
    log_info "下载运行库包: ${pkg}"
    curl_download "${apk_url}" "${apk_file}"
    # Alpine APK 含自定义扩展头，屏蔽无害告警以保持输出整洁
    if tar --help 2>&1 | grep -q -- '--warning'; then
      tar --warning=no-unknown-keyword -xzf "${apk_file}" -C "${extract_root}"
    else
      tar -xzf "${apk_file}" -C "${extract_root}" 2>/dev/null || true
    fi
  done

  if [[ -d "${extract_root}/lib" ]]; then
    cp -a "${extract_root}/lib/"*.so* "${CONCORD_LIB_DIR}/" 2>/dev/null || true
  fi
  if [[ -d "${extract_root}/usr/lib" ]]; then
    cp -a "${extract_root}/usr/lib/"*.so* "${CONCORD_LIB_DIR}/" 2>/dev/null || true
  fi

  local loader="${CONCORD_LIB_DIR}/ld-musl-${ARCH}.so.1"
  [[ -e "${loader}" ]] || die "未能在解压后的 Alpine 运行库中找到 ${loader}。"
  chmod 0755 "${loader}" || true

  # 生成独立包装脚本，将 musl 动态加载器与 lib 路径严格隔离在 CONCORD_ROOT 内
  cat > "${TMP_DIR}/concord-wrapper" <<EOF
#!/usr/bin/env bash
exec "${loader}" --library-path "${CONCORD_LIB_DIR}:${CONCORD_BIN_DIR}" "${CONCORD_BIN_DIR}/concord" "\$@"
EOF
  install -m 0755 "${TMP_DIR}/concord-wrapper" "${CONCORD_ENTRY}"
}

extract_concord_tarball() {
  local tarball="$1"
  local stage_dir="${TMP_DIR}/concord_stage"
  rm -rf "${stage_dir}"
  mkdir -p "${stage_dir}"
  tar -xzf "${tarball}" -C "${stage_dir}"

  local bin_found
  bin_found="$(find "${stage_dir}" -maxdepth 2 -type f -name 'concord' | head -n 1 || true)"
  [[ -n "${bin_found}" ]] || die "concord 压缩包中未找到可执行文件 'concord'。"

  local src_dir
  src_dir="$(dirname "${bin_found}")"

  mkdir -p "${CONCORD_BIN_DIR}" "${BIN_DIR}"
  rm -rf "${CONCORD_BIN_DIR:?}"/*
  cp -a "${src_dir}/." "${CONCORD_BIN_DIR}/"
  chmod 0755 "${CONCORD_BIN_DIR}/concord"
}

install_concord() {
  if [[ "${SKIP_CONCORD}" -eq 1 ]]; then
    if [[ -x "${CONCORD_ENTRY}" ]]; then
      log_info "已指定 --skip-concord，保留现有内核: ${CONCORD_ENTRY}"
    elif command -v concord >/dev/null 2>&1; then
      log_info "已指定 --skip-concord，检测到系统已有 concord: $(command -v concord)"
    else
      log_warn "已指定 --skip-concord，且当前未检测到可用的 concord 二进制；请确保后续手动安装并配置 app.toml 的 concord_bin。"
    fi
    return 0
  fi

  local glibc_ver
  glibc_ver="$(detect_glibc_version)"

  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 计划从 ${CONCORD_REPO} 安装 concord（版本: ${CONCORD_VERSION:-latest}，架构: ${ARCH}）"
    if [[ -n "${glibc_ver}" ]] && version_ge "${glibc_ver}" "${MIN_CONCORD_GNU_GLIBC}"; then
      log_info "[DRY-RUN] 检测到 glibc ${glibc_ver} >= ${MIN_CONCORD_GNU_GLIBC}，优先安装 gnu 包至 ${CONCORD_BIN_DIR} 并软链至 ${CONCORD_ENTRY}（校验失败自动回退 musl + Alpine ${ALPINE_BRANCH} 独立运行库）"
    else
      log_info "[DRY-RUN] 检测到 glibc '${glibc_ver:-musl/unknown}' < ${MIN_CONCORD_GNU_GLIBC}，将直接使用 musl 包安装至 ${CONCORD_BIN_DIR}，必要时自动拉取 Alpine ${ALPINE_BRANCH} 独立运行库至 ${CONCORD_LIB_DIR} 并生成 wrapper 至 ${CONCORD_ENTRY}"
    fi
    return 0
  fi

  require_cmd curl
  require_cmd tar
  require_cmd sha256sum

  log_info "正在查询上游 concord Release 信息（${CONCORD_REPO}）..."
  resolve_github_release "${CONCORD_REPO}" "${CONCORD_VERSION}" "concord" "concord" \
    || die "无法获取 ${CONCORD_REPO} 的 Release 信息（版本: ${CONCORD_VERSION:-latest}），请检查网络或版本号。"

  local tag gnu_url musl_url sums_file
  tag="${REL_TAG}"
  gnu_url="${REL_GNU_URL}"
  musl_url="${REL_MUSL_URL}"
  sums_file="${REL_SUMS_FILE}"

  log_info "目标 concord Release: ${tag:-unknown}"

  if [[ -z "${sums_file}" ]]; then
    log_warn "上游 Release 未提供 SHA256SUMS 文件，跳过哈希校验。"
  fi

  local installed_ok=0
  if [[ -n "${glibc_ver}" ]] && version_ge "${glibc_ver}" "${MIN_CONCORD_GNU_GLIBC}" && [[ -n "${gnu_url}" ]]; then
    log_info "宿主机 glibc ${glibc_ver} >= ${MIN_CONCORD_GNU_GLIBC}，优先安装 concord gnu 版本..."
    local gnu_name gnu_tar
    gnu_name="${gnu_url##*/}"
    gnu_tar="${TMP_DIR}/${gnu_name}"
    curl_download "${gnu_url}" "${gnu_tar}"
    if [[ -n "${sums_file}" ]]; then
      verify_sha256 "${gnu_tar}" "${gnu_name}" "${sums_file}"
    fi
    extract_concord_tarball "${gnu_tar}"
    rm -f "${CONCORD_ENTRY}"
    ln -sfn "${CONCORD_BIN_DIR}/concord" "${CONCORD_ENTRY}"

    if "${CONCORD_ENTRY}" --version >/dev/null 2>&1; then
      installed_ok=1
      CONCORD_INSTALLED_VER="$("${CONCORD_ENTRY}" --version 2>&1 | head -n 1)"
      log_info "concord (gnu) 安装并验证成功: ${CONCORD_INSTALLED_VER}"
    else
      log_warn "concord (gnu) 运行校验失败，自动切换为 musl 兼容模式..."
    fi
  else
    log_info "宿主机 glibc 为 '${glibc_ver:-musl/unknown}'（< ${MIN_CONCORD_GNU_GLIBC}），自动采用 concord musl 兼容模式..."
  fi

  if [[ "${installed_ok}" -eq 0 ]]; then
    [[ -n "${musl_url}" ]] || die "未在 ${CONCORD_REPO} Release 中找到 ${ARCH}-unknown-linux-musl.tar.gz 资产。"
    local musl_name musl_tar
    musl_name="${musl_url##*/}"
    musl_tar="${TMP_DIR}/${musl_name}"
    curl_download "${musl_url}" "${musl_tar}"
    if [[ -n "${sums_file}" ]]; then
      verify_sha256 "${musl_tar}" "${musl_name}" "${sums_file}"
    fi
    extract_concord_tarball "${musl_tar}"

    # 先尝试直接运行（静态 musl 或宿主机已具备兼容 musl 运行库时可直接软链）
    if "${CONCORD_BIN_DIR}/concord" --version >/dev/null 2>&1; then
      rm -f "${CONCORD_ENTRY}"
      ln -sfn "${CONCORD_BIN_DIR}/concord" "${CONCORD_ENTRY}"
    else
      install_alpine_musl_runtime
    fi

    if ! "${CONCORD_ENTRY}" --version >/dev/null 2>&1; then
      die "concord 运行验证失败（${CONCORD_ENTRY} --version 返回非零），请检查系统架构与网络环境。"
    fi
    CONCORD_INSTALLED_VER="$("${CONCORD_ENTRY}" --version 2>&1 | head -n 1)"
    log_info "concord (musl) 安装并验证成功: ${CONCORD_INSTALLED_VER}"
  fi
}

# ---------------------------------------------------------------------------
# 步骤 3：安装 cordtui 客户端
# ---------------------------------------------------------------------------
build_cordtui_from_source() {
  [[ -n "${REPO_ROOT}" ]] || die "未检测到本地 cordtui 源码仓库（缺少 Cargo.toml 与 crates/app），请先进入仓库目录再使用 --from-source。"
  require_cmd cargo

  local has_cordd=0
  if [[ -f "${REPO_ROOT}/crates/cordd/Cargo.toml" ]]; then
    has_cordd=1
  fi

  log_info "正在本地源码目录编译 cordtui（${REPO_ROOT}）..."
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    if [[ "${has_cordd}" -eq 1 ]]; then
      log_info "[DRY-RUN] (cd ${REPO_ROOT} && cargo build --release -p cordtui-app -p cordtui-cordd)"
      log_info "[DRY-RUN] install -m 0755 ${REPO_ROOT}/target/release/cordtui ${CORDTUI_ENTRY}"
      log_info "[DRY-RUN] install -m 0755 ${REPO_ROOT}/target/release/cordd ${CORDD_ENTRY}"
    else
      log_info "[DRY-RUN] (cd ${REPO_ROOT} && cargo build --release -p cordtui-app)"
      log_info "[DRY-RUN] install -m 0755 ${REPO_ROOT}/target/release/cordtui ${CORDTUI_ENTRY}"
    fi
    return 0
  fi

  (
    cd "${REPO_ROOT}"
    if [[ "${has_cordd}" -eq 1 ]]; then
      cargo build --release -p cordtui-app -p cordtui-cordd
    else
      cargo build --release -p cordtui-app
    fi
  )
  local built_bin="${REPO_ROOT}/target/release/cordtui"
  [[ -f "${built_bin}" ]] || die "编译完成后未找到产物: ${built_bin}"

  mkdir -p "${BIN_DIR}"
  install -m 0755 "${built_bin}" "${CORDTUI_ENTRY}"

  local built_cordd="${REPO_ROOT}/target/release/cordd"
  if [[ -f "${built_cordd}" ]]; then
    install -m 0755 "${built_cordd}" "${CORDD_ENTRY}"
    CORDD_INSTALLED_VER="$("${CORDD_ENTRY}" --version 2>&1 | head -n 1 || true)"
    log_info "cordd 安装成功（源码构建）: ${CORDD_INSTALLED_VER:-${CORDD_ENTRY}}"
  fi
}

install_local_cordd_if_specified() {
  [[ -n "${CORDD_BIN}" ]] || return 0
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 将本地二进制 ${CORDD_BIN} 安装至 ${CORDD_ENTRY} (0755)"
    return 0
  fi
  [[ -f "${CORDD_BIN}" ]] || die "指定的 --cordd-bin 文件不存在: ${CORDD_BIN}"
  mkdir -p "${BIN_DIR}"
  install -m 0755 "${CORDD_BIN}" "${CORDD_ENTRY}"
  CORDD_INSTALLED_VER="$("${CORDD_ENTRY}" --version 2>&1 | head -n 1 || true)"
  log_info "cordd 安装成功（本地二进制）: ${CORDD_INSTALLED_VER:-${CORDD_ENTRY}}"
}

install_cordtui() {
  # 优先级 1：用户直接提供本地二进制
  if [[ -n "${CORDTUI_BIN}" ]]; then
    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] 将本地二进制 ${CORDTUI_BIN} 安装至 ${CORDTUI_ENTRY} (0755)"
      install_local_cordd_if_specified
      return 0
    fi
    [[ -f "${CORDTUI_BIN}" ]] || die "指定的 --cordtui-bin 文件不存在: ${CORDTUI_BIN}"
    mkdir -p "${BIN_DIR}"
    install -m 0755 "${CORDTUI_BIN}" "${CORDTUI_ENTRY}"
    CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1 || true)"
    [[ -n "${CORDTUI_INSTALLED_VER}" ]] || die "安装后的 ${CORDTUI_ENTRY} 无法正常执行 --version。"
    log_info "cordtui 安装并验证成功（本地二进制）: ${CORDTUI_INSTALLED_VER}"
    install_local_cordd_if_specified
    return 0
  fi

  # 优先级 2：显式指定源码构建
  if [[ "${FROM_SOURCE}" -eq 1 ]]; then
    build_cordtui_from_source
    if [[ "${DRY_RUN}" -eq 0 ]]; then
      CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1)"
      log_info "cordtui 安装并验证成功（源码构建）: ${CORDTUI_INSTALLED_VER}"
    fi
    return 0
  fi

  # 优先级 3：从 GitHub Releases 下载预编译包（优先 musl，回退 gnu）
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 计划从 ${CORDTUI_REPO} 下载 cordtui Release（版本: ${CORDTUI_VERSION:-latest}，优先 ${ARCH}-unknown-linux-musl，回退 gnu，校验 SHA256SUMS）并安装至 ${CORDTUI_ENTRY}"
    if [[ -n "${REPO_ROOT}" ]]; then
      log_info "[DRY-RUN] 若仓库尚无公开 Release 且本机有 cargo，将自动回退源码构建（${REPO_ROOT}）"
    fi
    return 0
  fi

  require_cmd curl
  require_cmd tar
  require_cmd sha256sum

  log_info "正在查询 cordtui Release 信息（${CORDTUI_REPO}）..."
  if ! resolve_github_release "${CORDTUI_REPO}" "${CORDTUI_VERSION}" "cordtui" "cordtui"; then
    # 优先级 4：未发版且处于本地源码目录且 cargo 可用时自动回退源码构建
    if [[ -z "${CORDTUI_VERSION}" && -n "${REPO_ROOT}" ]] && command -v cargo >/dev/null 2>&1; then
      log_warn "未查询到 ${CORDTUI_REPO} 公开 Release，检测到本地源码仓库与 cargo，自动回退源码构建..."
      build_cordtui_from_source
      CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1)"
      log_info "cordtui 安装并验证成功（自动回退源码构建）: ${CORDTUI_INSTALLED_VER}"
      return 0
    fi
    die "无法从 ${CORDTUI_REPO} 获取 Release（版本: ${CORDTUI_VERSION:-latest}）。若尚未发布预编译版本，请克隆仓库后使用 --from-source，或通过 --cordtui-bin <path> 安装本地二进制。"
  fi

  local tag musl_url gnu_url chosen_url sums_file
  tag="${REL_TAG}"
  musl_url="${REL_MUSL_URL}"
  gnu_url="${REL_GNU_URL}"
  sums_file="${REL_SUMS_FILE}"

  if [[ -n "${musl_url}" ]]; then
    chosen_url="${musl_url}"
  elif [[ -n "${gnu_url}" ]]; then
    log_warn "Release ${tag} 未提供 musl 包，回退使用 gnu 包。"
    chosen_url="${gnu_url}"
  else
    die "Release ${tag:-unknown} 中未找到适用于 ${ARCH} 的 cordtui 压缩包。"
  fi

  local asset_name tarball
  asset_name="${chosen_url##*/}"
  tarball="${TMP_DIR}/${asset_name}"
  log_info "下载 cordtui: ${asset_name}"
  curl_download "${chosen_url}" "${tarball}"

  if [[ -n "${sums_file}" ]]; then
    verify_sha256 "${tarball}" "${asset_name}" "${sums_file}"
  else
    log_warn "cordtui Release 未提供 SHA256SUMS 文件，跳过哈希校验。"
  fi

  local stage_dir="${TMP_DIR}/cordtui_stage"
  mkdir -p "${stage_dir}" "${BIN_DIR}"
  tar -xzf "${tarball}" -C "${stage_dir}"

  local bin_found
  bin_found="$(find "${stage_dir}" -maxdepth 2 -type f -name 'cordtui' | head -n 1 || true)"
  [[ -n "${bin_found}" ]] || die "压缩包 ${asset_name} 中未找到 cordtui 可执行文件。"

  install -m 0755 "${bin_found}" "${CORDTUI_ENTRY}"
  CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1)"
  log_info "cordtui 安装并验证成功: ${CORDTUI_INSTALLED_VER}"

  local cordd_found
  cordd_found="$(find "${stage_dir}" -maxdepth 2 -type f -name 'cordd' | head -n 1 || true)"
  if [[ -n "${cordd_found}" ]]; then
    install -m 0755 "${cordd_found}" "${CORDD_ENTRY}"
    CORDD_INSTALLED_VER="$("${CORDD_ENTRY}" --version 2>&1 | head -n 1 || true)"
    log_info "cordd 安装并验证成功: ${CORDD_INSTALLED_VER:-${CORDD_ENTRY}}"
  else
    install_local_cordd_if_specified
  fi
}

# ---------------------------------------------------------------------------
# 步骤 4：初始化目录、安全默认配置与 systemd（严格幂等，不覆盖已有配置）
# ---------------------------------------------------------------------------
write_overrides_template() {
  local dest="$1"
  cat > "${dest}" <<'EOF'
# cordtui 全局覆写模板（所有订阅激活前均会与此文件深度合并）
# 说明：
# 1. external-controller 与 secret 由 cordtui 按 app.toml 自动锁定，无需在此重复配置。
# 2. 远程 SSH 服务器首次部署默认关闭 TUN，避免全局路由劫持导致 SSH 断联；
#    确认代理端口与节点可用且已配置路由排除策略后，再按需将 tun.enable 改为 true。
mixed-port: 7890
allow-lan: false
mode: rule
log-level: info
tun:
  enable: false
EOF
}

write_systemd_unit_fallback() {
  local unit_name="$1"
  local dest="$2"
  case "${unit_name}" in
    cordd.service)
      cat > "${dest}" <<'EOF'
[Unit]
Description=cordd Daemon for cordtui (Route 2 Native Concord IPC)
After=network-online.target nftables.service iptables.service
Wants=network-online.target
Conflicts=concord.service
StartLimitIntervalSec=60
StartLimitBurst=5

[Service]
Type=simple
User=cordtui
Group=cordtui
RuntimeDirectory=cordtui
RuntimeDirectoryMode=0750
StateDirectory=cordtui
StateDirectoryMode=0770
ConfigurationDirectory=cordtui
ConfigurationDirectoryMode=0770
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_BIND_SERVICE
NoNewPrivileges=true
ExecStart=/usr/local/bin/cordd --config-dir /etc/cordtui --state-dir /var/lib/cordtui --socket /run/cordtui/ctl.sock
Restart=on-failure
RestartSec=5
LimitNOFILE=1048576

[Install]
WantedBy=multi-user.target
EOF
      ;;
    concord.service)
      cat > "${dest}" <<'EOF'
[Unit]
Description=Concord Proxy Core (Standalone Mode for cordtui)
After=network-online.target nftables.service iptables.service
Wants=network-online.target
StartLimitIntervalSec=60
StartLimitBurst=5

[Service]
Type=simple
User=cordtui
Group=cordtui
# 属组权限 0770（安装时建议配合 `chown -R cordtui:cordtui /etc/cordtui /var/lib/cordtui && chmod 2770 ...`）
# 使加入 cordtui 组的运维用户与 cordtui-update.service 均可安全读写并保持属组一致
StateDirectory=cordtui
StateDirectoryMode=0770
ConfigurationDirectory=cordtui
ConfigurationDirectoryMode=0770
# 仅授予 TUN 与低端口绑定所需的最小权限，避免以完整 root 运行
AmbientCapabilities=CAP_NET_ADMIN CAP_NET_BIND_SERVICE
CapabilityBoundingSet=CAP_NET_ADMIN CAP_NET_BIND_SERVICE
NoNewPrivileges=true
ExecStartPre=/usr/local/bin/concord -t -c /etc/cordtui/active.yaml
ExecStart=/usr/local/bin/concord run -c /etc/cordtui/active.yaml -d /var/lib/cordtui
ExecReload=/bin/kill -HUP $MAINPID
Restart=on-failure
RestartSec=5
LimitNOFILE=1048576

[Install]
WantedBy=multi-user.target
EOF
      ;;
    cordtui-update.service)
      cat > "${dest}" <<'EOF'
[Unit]
Description=Update remote subscriptions and reload Concord via cordtui
After=network-online.target concord.service
Wants=network-online.target

[Service]
Type=oneshot
User=cordtui
Group=cordtui
NoNewPrivileges=true
ExecStart=/usr/local/bin/cordtui --config /etc/cordtui/app.toml profile update
EOF
      ;;
    cordtui-update.timer)
      cat > "${dest}" <<'EOF'
[Unit]
Description=Periodically update cordtui subscriptions (requires Phase 2 CLI subcommand)

[Timer]
Unit=cordtui-update.service
OnCalendar=*-*-* 04:00:00
RandomizedDelaySec=1800
Persistent=true

[Install]
WantedBy=timers.target
EOF
      ;;
    *)
      die "未知 systemd unit: ${unit_name}"
      ;;
  esac
}

install_systemd_units() {
  if [[ "${SKIP_SYSTEMD}" -eq 1 ]]; then
    log_info "已指定 --skip-systemd，跳过 systemd 服务文件安装。"
    return 0
  fi

  if ! command -v systemctl >/dev/null 2>&1; then
    log_warn "未检测到 systemctl，跳过 systemd 服务文件安装。"
    return 0
  fi

  local unit src_file
  for unit in concord.service cordd.service cordtui-update.service cordtui-update.timer; do
    src_file=""
    if [[ -n "${REPO_ROOT}" && -f "${REPO_ROOT}/packaging/systemd/${unit}" ]]; then
      src_file="${REPO_ROOT}/packaging/systemd/${unit}"
    fi

    if [[ "${DRY_RUN}" -eq 1 ]]; then
      if [[ -n "${src_file}" ]]; then
        log_info "[DRY-RUN] install -m 0644 ${src_file} ${SYSTEMD_DIR}/${unit}"
      else
        log_info "[DRY-RUN] 从内嵌模板写入 ${SYSTEMD_DIR}/${unit} (0644)"
      fi
      continue
    fi

    mkdir -p "${SYSTEMD_DIR}"
    if [[ -n "${src_file}" ]]; then
      install -m 0644 "${src_file}" "${SYSTEMD_DIR}/${unit}"
    else
      write_systemd_unit_fallback "${unit}" "${TMP_DIR}/${unit}"
      install -m 0644 "${TMP_DIR}/${unit}" "${SYSTEMD_DIR}/${unit}"
    fi
    log_info "已安装 systemd unit: ${SYSTEMD_DIR}/${unit}"
  done

  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] systemctl daemon-reload（不会在导入订阅前强行启动 concord.service）"
    return 0
  fi

  if [[ -d /run/systemd/system ]]; then
    systemctl daemon-reload
    log_info "已执行 systemctl daemon-reload（尚未导入订阅，暂不启动 concord.service）。"
  else
    log_warn "当前环境未以 systemd 作为 PID 1 运行，已跳过 systemctl daemon-reload。"
  fi
}

setup_system_config() {
  # 1. 创建低权限系统用户/组 cordtui（幂等）
  if ! id -u cordtui >/dev/null 2>&1; then
    local nologin_shell="/usr/sbin/nologin"
    if [[ ! -x "${nologin_shell}" ]]; then
      if [[ -x "/sbin/nologin" ]]; then
        nologin_shell="/sbin/nologin"
      else
        nologin_shell="/bin/false"
      fi
    fi
    log_info "创建低权限系统用户 cordtui..."
    run_cmd useradd --system --no-create-home --shell "${nologin_shell}" cordtui
  else
    log_info "系统用户 cordtui 已存在，跳过创建。"
  fi

  # 2. 创建并校准目录权限（2770 保持属组一致）
  run_cmd install -d -o cordtui -g cordtui -m 2770 "${CONFIG_DIR}" "${STATE_DIR}"
  run_cmd chown -R cordtui:cordtui "${CONFIG_DIR}" "${STATE_DIR}"
  run_cmd chmod 2770 "${CONFIG_DIR}" "${STATE_DIR}"

  # 若通过 sudo 运行，将原始非 root 用户加入 cordtui 组便于日常无 sudo 附着 TUI
  if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]]; then
    if id -nG "${SUDO_USER}" 2>/dev/null | tr ' ' '\n' | grep -qx 'cordtui'; then
      log_info "用户 ${SUDO_USER} 已属于 cordtui 组。"
    else
      log_info "将用户 ${SUDO_USER} 加入 cordtui 组..."
      run_cmd usermod -aG cordtui "${SUDO_USER}"
      ADDED_SUDO_USER_TO_GROUP=1
    fi
  fi

  # 3. 幂等初始化 /etc/cordtui/app.toml（绝不覆盖已有配置）
  if [[ -e "${APP_TOML}" ]]; then
    log_info "配置文件 ${APP_TOML} 已存在，保留原文件不变。"
  elif [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 生成随机 secret 并写入 ${APP_TOML}（deployment = \"system\", 0640, cordtui:cordtui）"
  else
    local secret tmp_cfg
    secret="$(generate_secret)"
    tmp_cfg="${TMP_DIR}/app.toml"
    (
      umask 077
      cat > "${tmp_cfg}" <<EOF
[backend]
mode = "${BACKEND_MODE}"
socket = "${DAEMON_SOCKET}"
controller = "http://127.0.0.1:9090"
secret = "${secret}"
concord_bin = "${CONCORD_ENTRY}"
deployment = "system"
config_dir = "${CONFIG_DIR}"
state_dir = "${STATE_DIR}"
active_config_path = "${CONFIG_DIR}/active.yaml"

[ui]
delay_test_url = "https://www.gstatic.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
mouse_enabled = true

[logging]
level = "info"
EOF
    )
    install -o cordtui -g cordtui -m 0640 "${tmp_cfg}" "${APP_TOML}"
    log_info "已生成系统级配置文件: ${APP_TOML}（权限 0640，已自动写入随机 secret）"
  fi

  # 4. 幂等初始化 /etc/cordtui/overrides.yaml（绝不覆盖已有配置）
  if [[ -e "${OVERRIDES_YAML}" ]]; then
    log_info "覆写文件 ${OVERRIDES_YAML} 已存在，保留原文件不变。"
  elif [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 写入安全默认模板 ${OVERRIDES_YAML}（tun.enable: false, 0640, cordtui:cordtui）"
  else
    local tmp_ovr="${TMP_DIR}/overrides.yaml"
    write_overrides_template "${tmp_ovr}"
    install -o cordtui -g cordtui -m 0640 "${tmp_ovr}" "${OVERRIDES_YAML}"
    log_info "已生成默认安全覆写模板: ${OVERRIDES_YAML}（默认关闭 TUN 防止 SSH 断联）"
  fi

  # 5. 安装系统级 Bash 动态同步钩子（让此后新开的所有交互式 Bash 会话自动跟随 sysproxy 开关同步）
  if [[ -d /etc/profile.d && ! -L /etc/profile.d ]]; then
    local hook_file="/etc/profile.d/cordtui-proxy-hook.sh"
    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] 安装系统级 Bash 代理同步钩子 ${hook_file}（0644, root:root）"
    else
      local tmp_hook="${TMP_DIR}/cordtui-proxy-hook.sh"
      cat > "${tmp_hook}" <<'HOOK_EOF'
# >>> cordtui sysproxy hook >>>
# 仅在交互式 Bash 会话中启用，避免影响 POSIX /bin/sh 或非交互脚本。
[ -n "${BASH_VERSION:-}" ] || return 0
case "$-" in
  *i*) ;;
  *) return 0 ;;
esac
_cordtui_sync_proxy() {
  local _cordtui_env=""
  local _cordtui_sys="/etc/cordtui/proxy.env"
  local _cordtui_prof="/etc/profile.d/cordtui-proxy.sh"
  local _cordtui_usr=""
  if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    _cordtui_usr="${XDG_CONFIG_HOME}/cordtui/proxy.env"
  elif [ -n "${HOME:-}" ]; then
    _cordtui_usr="${HOME}/.config/cordtui/proxy.env"
  fi
  if [ -f "$_cordtui_sys" ]; then
    _cordtui_env="$_cordtui_sys"
  elif [ -f "$_cordtui_prof" ]; then
    _cordtui_env="$_cordtui_prof"
  elif [ -n "$_cordtui_usr" ] && [ -f "$_cordtui_usr" ]; then
    _cordtui_env="$_cordtui_usr"
  fi
  if [ -n "$_cordtui_env" ]; then
    local _cordtui_sig
    _cordtui_sig="$(cksum "$_cordtui_env" 2>/dev/null || wc -c < "$_cordtui_env" 2>/dev/null)"
    if [ "${_CORDTUI_PROXY_SIG:-}" != "$_cordtui_env:$_cordtui_sig" ]; then
      . "$_cordtui_env"
      _CORDTUI_PROXY_SIG="$_cordtui_env:$_cordtui_sig"
    fi
  elif [ "${CORDTUI_PROXY_ACTIVE:-}" = "1" ]; then
    unset http_proxy https_proxy all_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY no_proxy NO_PROXY CORDTUI_PROXY_ACTIVE CORDTUI_PROXY_PORT
    unset _CORDTUI_PROXY_SIG
  fi
}
case ";${PROMPT_COMMAND:-};" in
  *";_cordtui_sync_proxy;"*) ;;
  *) PROMPT_COMMAND="_cordtui_sync_proxy${PROMPT_COMMAND:+;${PROMPT_COMMAND}}" ;;
esac
_cordtui_sync_proxy
# <<< cordtui sysproxy hook <<<
HOOK_EOF
      install -o root -g root -m 0644 "${tmp_hook}" "${hook_file}"
      log_info "已安装系统级 Bash 代理同步钩子: ${hook_file}（新开 SSH/Bash 会话自动同步系统代理开关）"
    fi
  fi

  # 6. 安装 systemd units
  install_systemd_units
}

setup_user_config() {
  run_cmd mkdir -p "${BIN_DIR}" "${CONFIG_DIR}" "${STATE_DIR}"
  run_cmd chmod 0700 "${CONFIG_DIR}" "${STATE_DIR}"

  if [[ -e "${APP_TOML}" ]]; then
    log_info "配置文件 ${APP_TOML} 已存在，保留原文件不变。"
  elif [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 生成随机 secret 并写入 ${APP_TOML}（deployment = \"user\", 0600）"
  else
    local secret tmp_cfg
    secret="$(generate_secret)"
    tmp_cfg="${TMP_DIR}/app.toml"
    (
      umask 077
      cat > "${tmp_cfg}" <<EOF
[backend]
mode = "${BACKEND_MODE}"
socket = "${DAEMON_SOCKET}"
controller = "http://127.0.0.1:9090"
secret = "${secret}"
concord_bin = "${CONCORD_ENTRY}"
deployment = "user"

[ui]
delay_test_url = "https://www.gstatic.com/generate_204"
delay_test_timeout_ms = 5000
delay_test_concurrency = 16
mouse_enabled = true

[logging]
level = "info"
EOF
    )
    install -m 0600 "${tmp_cfg}" "${APP_TOML}"
    log_info "已生成单用户配置文件: ${APP_TOML}（权限 0600，已自动写入随机 secret）"
  fi

  if [[ -e "${OVERRIDES_YAML}" ]]; then
    log_info "覆写文件 ${OVERRIDES_YAML} 已存在，保留原文件不变。"
  elif [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 写入安全默认模板 ${OVERRIDES_YAML}（tun.enable: false, 0600）"
  else
    local tmp_ovr="${TMP_DIR}/overrides.yaml"
    write_overrides_template "${tmp_ovr}"
    install -m 0600 "${tmp_ovr}" "${OVERRIDES_YAML}"
    log_info "已生成默认安全覆写模板: ${OVERRIDES_YAML}（默认关闭 TUN 防止 SSH 断联）"
  fi

  # 单用户模式：若存在 ~/.bashrc，自动幂等安装轻量 Bash 动态同步钩子
  if [[ -n "${HOME:-}" && -f "${HOME}/.bashrc" && ! -L "${HOME}/.bashrc" ]]; then
    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] 调用 ${CORDTUI_ENTRY} sysproxy install-hook 写入 ~/.bashrc"
    elif "${CORDTUI_ENTRY}" sysproxy install-hook >/dev/null 2>&1; then
      log_info "已为 ${HOME}/.bashrc 安装系统代理动态同步钩子（新开 Bash 会话自动生效）"
    else
      log_warn "未能自动安装 Bash 代理同步钩子，可稍后手动执行：${CORDTUI_ENTRY} sysproxy install-hook"
    fi
  fi
}

# ---------------------------------------------------------------------------
# 步骤 5：安装完成友好引导
# ---------------------------------------------------------------------------
print_summary() {
  printf '\n============================================================\n'
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    printf 'cordtui 安装演练完成（--dry-run，未对系统做任何更改）\n'
  else
    printf 'cordtui 安装完成！\n'
  fi
  printf '============================================================\n'
  printf '部署模式     : %s\n' "${MODE}"
  printf '后端模式     : %s\n' "${BACKEND_MODE}"
  printf '系统架构     : %s\n' "${ARCH}"
  printf 'cordtui 路径 : %s%s\n' "${CORDTUI_ENTRY}" "${CORDTUI_INSTALLED_VER:+ (${CORDTUI_INSTALLED_VER})}"
  if [[ -n "${CORDD_INSTALLED_VER:-}" || -x "${CORDD_ENTRY}" ]]; then
    printf 'cordd 路径   : %s%s\n' "${CORDD_ENTRY}" "${CORDD_INSTALLED_VER:+ (${CORDD_INSTALLED_VER})}"
  fi
  if [[ "${SKIP_CONCORD}" -eq 0 ]]; then
    printf 'concord 路径 : %s%s\n' "${CONCORD_ENTRY}" "${CONCORD_INSTALLED_VER:+ (${CONCORD_INSTALLED_VER})}"
  else
    printf 'concord 状态 : 已跳过 (--skip-concord)\n'
  fi
  printf '主配置文件   : %s\n' "${APP_TOML}"
  printf '覆写模板     : %s\n' "${OVERRIDES_YAML}"

  if [[ "${MODE}" == "system" ]]; then
    printf '\n后续 3 步开始使用（系统级 systemd 模式）：\n'
    if [[ "${BACKEND_MODE}" == "daemon" ]]; then
      printf '  1. 启动后台 cordd 守护进程（路线 2，提供 %s 控制面）：\n' "${DAEMON_SOCKET}"
      printf '     sudo systemctl enable --now cordd.service\n'
      printf '  2. 导入订阅：\n'
      printf '     sudo -u cordtui %s --config %s \\\n' "${CORDTUI_ENTRY}" "${APP_TOML}"
      printf '       profile import-url my-sub "https://example.com/subscribe?token=<your-token>"\n'
      printf '  3. 查看并激活配置（生成 %s/active.yaml 并热生效），随后进入 TUI：\n' "${CONFIG_DIR}"
      printf '     sudo -u cordtui %s --config %s profile list\n' "${CORDTUI_ENTRY}" "${APP_TOML}"
      printf '     sudo -u cordtui %s --config %s profile activate <profile-id>\n' "${CORDTUI_ENTRY}" "${APP_TOML}"
      printf '     cordtui\n'
    else
      printf '  1. 导入订阅：\n'
      printf '     sudo -u cordtui %s --config %s \\\n' "${CORDTUI_ENTRY}" "${APP_TOML}"
      printf '       profile import-url my-sub "https://example.com/subscribe?token=<your-token>"\n'
      printf '  2. 查看并激活配置（生成 %s/active.yaml）：\n' "${CONFIG_DIR}"
      printf '     sudo -u cordtui %s --config %s profile list\n' "${CORDTUI_ENTRY}" "${APP_TOML}"
      printf '     sudo -u cordtui %s --config %s profile activate <profile-id> || true\n' "${CORDTUI_ENTRY}" "${APP_TOML}"
      printf '  3. 启动后台 concord 服务并进入 TUI：\n'
      printf '     sudo systemctl enable --now concord.service\n'
      printf '     # （可选）启用每日定时自动更新订阅：\n'
      printf '     sudo systemctl enable --now cordtui-update.timer\n'
      printf '     cordtui\n'
    fi
    if [[ "${ADDED_SUDO_USER_TO_GROUP:-0}" -eq 1 ]]; then
      printf '\n提示：已将用户 %s 加入 cordtui 组，请重新登录 SSH 或执行 `newgrp cordtui` 后即可无 sudo 直接运行 cordtui。\n' "${SUDO_USER}"
    fi
  else
    printf '\n后续 3 步开始使用（单用户模式）：\n'
    if [[ ":${PATH}:" != *":${BIN_DIR}:"* ]]; then
      printf '  [提示] 请先将 %s 加入 PATH：\n' "${BIN_DIR}"
      printf '         export PATH="%s:$PATH"\n\n' "${BIN_DIR}"
    fi
    if [[ "${BACKEND_MODE}" == "daemon" ]]; then
      printf '  1. 启动后台 cordd 守护进程（路线 2）：\n'
      printf '     nohup %s --config-dir "%s" --state-dir "%s" --socket "%s" --concord-bin "%s" > "%s/cordd.log" 2>&1 &\n' \
        "${CORDD_ENTRY}" "${CONFIG_DIR}" "${STATE_DIR}" "${DAEMON_SOCKET}" "${CONCORD_ENTRY}" "${STATE_DIR}"
      printf '  2. 导入订阅：\n'
      printf '     %s profile import-url my-sub "https://example.com/subscribe?token=<your-token>"\n' "${CORDTUI_ENTRY}"
      printf '  3. 查看并激活配置并进入 TUI：\n'
      printf '     %s profile list\n' "${CORDTUI_ENTRY}"
      printf '     %s profile activate <profile-id>\n' "${CORDTUI_ENTRY}"
      printf '     %s\n' "${CORDTUI_ENTRY}"
    else
      printf '  1. 导入订阅：\n'
      printf '     %s profile import-url my-sub "https://example.com/subscribe?token=<your-token>"\n' "${CORDTUI_ENTRY}"
      printf '  2. 查看并激活配置（生成 %s/runtime/active.yaml）：\n' "${CONFIG_DIR}"
      printf '     %s profile list\n' "${CORDTUI_ENTRY}"
      printf '     %s profile activate <profile-id> || true\n' "${CORDTUI_ENTRY}"
      printf '  3. 启动后台 concord 内核并进入 TUI：\n'
      printf '     nohup %s run -c "%s/runtime/active.yaml" -d "%s" > "%s/concord.log" 2>&1 &\n' \
        "${CONCORD_ENTRY}" "${CONFIG_DIR}" "${STATE_DIR}" "${STATE_DIR}"
      printf '     %s\n' "${CORDTUI_ENTRY}"
    fi
  fi

  printf '\n代理模式说明：\n'
  if [[ "${MODE}" == "system" ]]; then
    printf '  - 系统代理（环境变量）: 新开 Bash 会话回车自动同步 + APT；已打开的老会话需执行一次 source /etc/profile.d/cordtui-proxy-hook.sh\n'
  else
    printf '  - 系统代理（环境变量）: 新开 Bash 会话回车自动同步；已打开的老会话需执行一次 source ~/.bashrc\n'
  fi
  printf '  - 虚拟网卡 TUN（内核）: 立即透明接管整机流量（含所有已打开的 SSH 会话与后台进程，推荐）\n'
  printf '\n日常升级与卸载（无需单独脚本，直接通过 CLI 子命令完成）：\n'
  if [[ "${MODE}" == "system" ]]; then
    printf '  - 升级 cordtui 与 concord : sudo cordtui upgrade\n'
    printf '  - 仅升级 cordtui 本体     : sudo cordtui upgrade --cordtui-only\n'
    printf '  - 安全卸载（保留配置）    : sudo cordtui uninstall\n'
    printf '  - 彻底卸载（含配置数据）  : sudo cordtui uninstall --purge\n'
  else
    printf '  - 升级 cordtui 与 concord : cordtui upgrade\n'
    printf '  - 仅升级 cordtui 本体     : cordtui upgrade --cordtui-only\n'
    printf '  - 安全卸载（保留配置）    : cordtui uninstall\n'
    printf '  - 彻底卸载（含配置数据）  : cordtui uninstall --purge\n'
  fi
  printf '\n'
}

# ---------------------------------------------------------------------------
# 主入口
# ---------------------------------------------------------------------------
main() {
  CONCORD_INSTALLED_VER=""
  CORDTUI_INSTALLED_VER=""
  CORDD_INSTALLED_VER=""
  ADDED_SUDO_USER_TO_GROUP=0

  parse_args "$@"
  detect_repo_root
  resolve_mode
  detect_arch
  init_paths

  TMP_DIR="$(mktemp -d)"

  log_info "开始安装 cordtui（模式: ${MODE}，架构: ${ARCH}）"
  install_concord
  install_cordtui

  if [[ "${MODE}" == "system" ]]; then
    setup_system_config
  else
    setup_user_config
  fi

  print_summary
}

main "$@"
