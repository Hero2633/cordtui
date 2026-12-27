#!/usr/bin/env bash
# cordtui 一键安装脚本（系统级 systemd + cordd 原生 IPC 守护进程，零配置开箱即用）

set -euo pipefail

# ---------------------------------------------------------------------------
# 全局常量与默认值
# ---------------------------------------------------------------------------
CORDTUI_REPO="${CORDTUI_REPO:-Hero2633/cordtui}"
CONCORD_REPO="${CONCORD_REPO:-concord-net/concord}"
ALPINE_BRANCH="${ALPINE_BRANCH:-v3.21}"
ALPINE_MIRROR="${ALPINE_MIRROR:-https://dl-cdn.alpinelinux.org/alpine}"
MIN_CONCORD_GNU_GLIBC="2.39"

BIN_DIR="/usr/local/bin"
CONCORD_ROOT="/opt/concord"
CONCORD_BIN_DIR="${CONCORD_ROOT}/bin"
CONCORD_LIB_DIR="${CONCORD_ROOT}/lib"
CONFIG_DIR="/etc/cordtui"
STATE_DIR="/var/lib/cordtui"
SYSTEMD_DIR="/etc/systemd/system"
DAEMON_SOCKET="/run/cordtui/ctl.sock"

CONCORD_ENTRY="${BIN_DIR}/concord"
CORDTUI_ENTRY="${BIN_DIR}/cordtui"
CORDD_ENTRY="${BIN_DIR}/cordd"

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

一键安装上游 concord 内核、cordd 守护进程、cordtui 客户端及 cordd.service，
安装完成后自动启用并启动 cordd.service，无需任何手动配置。

选项:
  --cordtui-version <tag>    指定 cordtui GitHub Release 版本号（默认自动获取最新 Release）
  --concord-version <tag>    指定 concord GitHub Release 版本号（默认自动获取最新 Release）
  --cordtui-bin <path>       直接安装本地已有 cordtui 可执行文件（离线/未发版环境）
  --cordd-bin <path>         直接安装本地已有 cordd 可执行文件（配合 --cordtui-bin 使用）
  --from-source              在本地仓库目录执行 cargo build --release 构建安装 cordtui 与 cordd
  --skip-concord             跳过上游 concord 内核安装
  --skip-systemd             跳过 cordd.service 安装与启动
  --dry-run                  演练模式：仅打印将执行的操作，不修改系统文件
  -h, --help                 显示本帮助信息

环境变量:
  CORDTUI_REPO               cordtui GitHub 仓库（默认: Hero2633/cordtui）
  CONCORD_REPO               concord GitHub 仓库（默认: concord-net/concord）
  ALPINE_BRANCH              musl 兼容运行库 Alpine 分支（默认: v3.21）
  ALPINE_MIRROR              Alpine 镜像地址（默认: https://dl-cdn.alpinelinux.org/alpine）
  GITHUB_TOKEN               可选，用于提高 GitHub API 匿名请求限额

示例:
  # 一键安装（推荐 Linux Server）
  sudo ./scripts/install.sh

  # 本地仓库源码构建安装
  sudo ./scripts/install.sh --from-source

  # 演练安装流程（不修改系统）
  ./scripts/install.sh --dry-run
EOF
}

parse_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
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

check_environment() {
  if [[ "${EUID}" -ne 0 && "${DRY_RUN}" -eq 0 ]]; then
    die "本脚本需要 root 权限，请使用 sudo 重新运行（仅预览步骤可加 --dry-run）。"
  fi

  if [[ "${SKIP_SYSTEMD}" -eq 0 ]]; then
    if ! command -v systemctl >/dev/null 2>&1; then
      if [[ "${DRY_RUN}" -eq 1 ]]; then
        log_warn "未检测到 systemctl，演练模式继续输出计划。"
      else
        die "未检测到 systemctl：cordtui 依赖 systemd 托管 cordd.service（如仅安装二进制可加 --skip-systemd）。"
      fi
    elif [[ ! -d /run/systemd/system ]]; then
      if [[ "${DRY_RUN}" -eq 1 ]]; then
        log_warn "当前环境未以 systemd 作为 PID 1 运行，演练模式继续输出计划。"
      else
        die "当前环境未以 systemd 作为 PID 1 运行，无法启用 cordd.service（如仅安装二进制可加 --skip-systemd）。"
      fi
    fi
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
  local -a args=(-q -fsSL --proto '=https' --max-time 20 --retry 1 -H "Accept: application/vnd.github+json" -A cordtui-installer)
  if [[ -n "${GITHUB_TOKEN:-}" ]]; then
    [[ "$GITHUB_TOKEN" != *$'\n'* && "$GITHUB_TOKEN" != *$'\r'* ]] || return 1
    printf 'Authorization: Bearer %s\n' "$GITHUB_TOKEN" | curl "${args[@]}" -H @- "$url"
  else
    curl "${args[@]}" "$url"
  fi
}

curl_download() {
  curl -q -fsSL --proto '=https' --connect-timeout 15 --max-time 180 --retry 3 --retry-delay 2 -A cordtui-installer "$1" -o "$2"
}

# 指定版本不重复解析 latest。自动发现只接受正式发布，资源名固定到标签和架构。
resolve_github_release() {
  local repo="$1" wanted="$2" prefix="$3" label="$4"
  local metadata="${TMP_DIR}/${label}_release.json" location base version abi name
  [[ "$repo" =~ ^[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+$ && "$repo" != *..* ]] || return 1
  REL_TAG="$wanted"
  REL_GNU_URL=""
  REL_MUSL_URL=""
  REL_SUMS_FILE="${TMP_DIR}/${label}_SHA256SUMS"
  if [[ -z "$wanted" ]]; then
    if curl_github_api "https://api.github.com/repos/${repo}/releases/latest" >"$metadata" 2>/dev/null; then
      grep -Eq '"draft"[[:space:]]*:[[:space:]]*false' "$metadata" || return 1
      grep -Eq '"prerelease"[[:space:]]*:[[:space:]]*false' "$metadata" || return 1
      REL_TAG="$(grep -oE '"tag_name"[[:space:]]*:[[:space:]]*"[^"]+"' "$metadata" | cut -d'"' -f4)"
    else
      location="$(curl -q -fsSL --proto '=https' --max-time 20 -o /dev/null -w '%{url_effective}' "https://github.com/${repo}/releases/latest")" || return 1
      [[ "$location" == "https://github.com/${repo}/releases/tag/"* ]] || return 1
      REL_TAG="${location##*/releases/tag/}"
    fi
    REL_TAG="${REL_TAG//%2B/+}"
    REL_TAG="${REL_TAG//%2b/+}"
    [[ "$REL_TAG" =~ ^[vV]?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(\+(0|[1-9][0-9]*))?$ ]] || return 1
  fi
  [[ "$REL_TAG" =~ ^[a-zA-Z0-9_][a-zA-Z0-9_.+-]*$ && "$REL_TAG" != *..* ]] || return 1
  base="https://github.com/${repo}/releases/download/$(url_encode_tag "$REL_TAG")"
  curl_download "${base}/SHA256SUMS" "$REL_SUMS_FILE" || die "缺少 SHA256SUMS，拒绝安装 ${label}。"
  version="$REL_TAG"
  if [[ "$prefix" == concord ]]; then version="${version//+/.}"; fi
  for abi in gnu musl; do
    name="${prefix}-${version}-${ARCH}-unknown-linux-${abi}.tar.gz"
    if awk -v file="$name" '{sub(/^\*/, "", $2); sub(/^\.\//, "", $2); if ($2==file) seen++} END{exit seen!=1}' "$REL_SUMS_FILE"; then
      if [[ "$abi" == gnu ]]; then REL_GNU_URL="${base}/${name}"; else REL_MUSL_URL="${base}/${name}"; fi
    fi
  done
  [[ -n "$REL_GNU_URL" || -n "$REL_MUSL_URL" ]]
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
      if (fname == name && NF == 2) { print tolower($1) }
    }
  ' "${sums_file}")"

  [[ "$expected" =~ ^[a-f0-9]{64}$ ]] || die "SHA256SUMS 中未找到文件 '${asset_name}' 的校验记录，已中止安装。"

  actual="$(sha256sum "${file_path}" | awk '{print $1}')"
  if [[ "${actual}" != "${expected}" ]]; then
    die "文件 '${asset_name}' SHA256 校验失败。"
  fi
  log_info "SHA256 校验通过: ${asset_name}"
}

# ---------------------------------------------------------------------------
# 步骤 1：安装上游 concord 内核（含新旧 glibc 自动兼容）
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
  tar --no-same-owner --no-same-permissions -xzf "${tarball}" -C "${stage_dir}"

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
      log_warn "已指定 --skip-concord，且当前未检测到可用的 concord 二进制；请确保 /usr/local/bin/concord 或 PATH 中已安装 concord。"
    fi
    return 0
  fi

  local glibc_ver
  glibc_ver="$(detect_glibc_version)"

  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 计划从 ${CONCORD_REPO} 安装 concord（版本: ${CONCORD_VERSION:-latest}，架构: ${ARCH}）"
    if [[ -n "${glibc_ver}" ]] && version_ge "${glibc_ver}" "${MIN_CONCORD_GNU_GLIBC}"; then
      log_info "[DRY-RUN] 检测到 glibc ${glibc_ver} >= ${MIN_CONCORD_GNU_GLIBC}，优先安装 gnu 包至 ${CONCORD_BIN_DIR} 并软链至 ${CONCORD_ENTRY}（运行库不兼容时回退 musl + Alpine ${ALPINE_BRANCH} 独立运行库）"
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

  [[ -s "$sums_file" ]] || die "缺少 Concord 的 SHA256SUMS。"

  local installed_ok=0
  if [[ -n "${glibc_ver}" ]] && version_ge "${glibc_ver}" "${MIN_CONCORD_GNU_GLIBC}" && [[ -n "${gnu_url}" ]]; then
    log_info "宿主机 glibc ${glibc_ver} >= ${MIN_CONCORD_GNU_GLIBC}，优先安装 concord gnu 版本..."
    local gnu_name gnu_tar
    gnu_name="${gnu_url##*/}"
    gnu_tar="${TMP_DIR}/${gnu_name}"
    curl_download "${gnu_url}" "${gnu_tar}"
    verify_sha256 "${gnu_tar}" "${gnu_name}" "${sums_file}"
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
    log_info "当前 glibc 或发布资源选择了 Concord musl 包。"
  fi

  if [[ "${installed_ok}" -eq 0 ]]; then
    [[ -n "${musl_url}" ]] || die "未在 ${CONCORD_REPO} Release 中找到 ${ARCH}-unknown-linux-musl.tar.gz 资产。"
    local musl_name musl_tar
    musl_name="${musl_url##*/}"
    musl_tar="${TMP_DIR}/${musl_name}"
    curl_download "${musl_url}" "${musl_tar}"
    verify_sha256 "${musl_tar}" "${musl_name}" "${sums_file}"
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
  local version="${CONCORD_INSTALLED_VER##* }" target="${tag#v}"
  [[ "${version#v}" == "$target" || "${version#v}" == "${target%%+*}" ]] || die "Concord 版本与目标标签不一致。"
  if [[ -f "${CONFIG_DIR}/active.yaml" ]]; then
    timeout 30 "$CONCORD_ENTRY" -t -c "${CONFIG_DIR}/active.yaml" >/dev/null 2>&1 || die "Concord 无法校验当前配置。"
  fi
  record_release "${CONCORD_BIN_DIR}/concord" "$tag"
}

# ---------------------------------------------------------------------------
# 步骤 2：安装 cordtui 客户端与 cordd 守护进程
# ---------------------------------------------------------------------------
build_from_source() {
  [[ -n "${REPO_ROOT}" ]] || die "未检测到本地 cordtui 源码仓库（缺少 Cargo.toml 与 crates/app），请先进入仓库目录再使用 --from-source。"

  log_info "正在本地源码目录编译 cordtui 与 cordd（${REPO_ROOT}）..."
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] (cd ${REPO_ROOT} && cargo build --release -p cordtui-app -p cordtui-cordd)"
    log_info "[DRY-RUN] install -m 0755 ${REPO_ROOT}/target/release/cordtui ${CORDTUI_ENTRY}"
    log_info "[DRY-RUN] install -m 0755 ${REPO_ROOT}/target/release/cordd ${CORDD_ENTRY}"
    return 0
  fi

  require_cmd cargo

  (
    cd "${REPO_ROOT}"
    cargo build --release -p cordtui-app -p cordtui-cordd
  )

  local built_tui="${REPO_ROOT}/target/release/cordtui"
  local built_cordd="${REPO_ROOT}/target/release/cordd"
  [[ -f "${built_tui}" ]] || die "编译完成后未找到产物: ${built_tui}"
  [[ -f "${built_cordd}" ]] || die "编译完成后未找到产物: ${built_cordd}"

  mkdir -p "${BIN_DIR}"
  install -m 0755 "${built_tui}" "${CORDTUI_ENTRY}"
  install -m 0755 "${built_cordd}" "${CORDD_ENTRY}"

  CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1)"
  CORDD_INSTALLED_VER="$("${CORDD_ENTRY}" --version 2>&1 | head -n 1 || true)"
  log_info "cordtui 安装并验证成功（源码构建）: ${CORDTUI_INSTALLED_VER}"
  log_info "cordd 安装并验证成功（源码构建）: ${CORDD_INSTALLED_VER:-${CORDD_ENTRY}}"
}

install_local_binaries() {
  local cordd_src="${CORDD_BIN}"
  if [[ -z "${cordd_src}" ]]; then
    local sibling
    sibling="$(dirname "${CORDTUI_BIN}")/cordd"
    if [[ -f "${sibling}" ]]; then
      cordd_src="${sibling}"
    fi
  fi

  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 将本地二进制 ${CORDTUI_BIN} 安装至 ${CORDTUI_ENTRY} (0755)"
    if [[ -n "${cordd_src}" ]]; then
      log_info "[DRY-RUN] 将本地二进制 ${cordd_src} 安装至 ${CORDD_ENTRY} (0755)"
    else
      log_warn "[DRY-RUN] 未指定 --cordd-bin 且同目录未发现 cordd，实际安装时需提供 --cordd-bin。"
    fi
    return 0
  fi

  [[ -f "${CORDTUI_BIN}" ]] || die "指定的 --cordtui-bin 文件不存在: ${CORDTUI_BIN}"
  [[ -n "${cordd_src}" && -f "${cordd_src}" ]] || die "缺少 cordd 二进制：请通过 --cordd-bin <path> 指定或将 cordd 与 cordtui 置于同一目录。"

  mkdir -p "${BIN_DIR}"
  install -m 0755 "${CORDTUI_BIN}" "${CORDTUI_ENTRY}"
  install -m 0755 "${cordd_src}" "${CORDD_ENTRY}"

  CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1 || true)"
  [[ -n "${CORDTUI_INSTALLED_VER}" ]] || die "安装后的 ${CORDTUI_ENTRY} 无法正常执行 --version。"
  CORDD_INSTALLED_VER="$("${CORDD_ENTRY}" --version 2>&1 | head -n 1 || true)"
  log_info "cordtui 安装并验证成功（本地二进制）: ${CORDTUI_INSTALLED_VER}"
  log_info "cordd 安装并验证成功（本地二进制）: ${CORDD_INSTALLED_VER:-${CORDD_ENTRY}}"
}

install_cordtui_and_cordd() {
  # 优先级 1：用户直接提供本地二进制
  if [[ -n "${CORDTUI_BIN}" ]]; then
    install_local_binaries
    return 0
  fi

  # 优先级 2：显式指定源码构建
  if [[ "${FROM_SOURCE}" -eq 1 ]]; then
    build_from_source
    return 0
  fi

  # 优先级 3：从 GitHub Releases 下载预编译包（优先 musl，回退 gnu）
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 计划从 ${CORDTUI_REPO} 下载 Release（版本: ${CORDTUI_VERSION:-latest}，优先 ${ARCH}-unknown-linux-musl，回退 gnu，校验 SHA256SUMS）并安装 cordtui 与 cordd 至 ${BIN_DIR}"
    return 0
  fi

  require_cmd curl
  require_cmd tar
  require_cmd sha256sum

  log_info "正在查询 cordtui Release 信息（${CORDTUI_REPO}）..."
  if ! resolve_github_release "${CORDTUI_REPO}" "${CORDTUI_VERSION}" "cordtui" "cordtui"; then
    die "无法从 ${CORDTUI_REPO} 获取 Release（版本: ${CORDTUI_VERSION:-latest}）。若尚未发布预编译版本，请克隆仓库后使用 --from-source，或通过 --cordtui-bin / --cordd-bin 安装本地二进制。"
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
  log_info "下载 cordtui Release 包: ${asset_name}"
  curl_download "${chosen_url}" "${tarball}"

  verify_sha256 "${tarball}" "${asset_name}" "${sums_file}"

  local stage_dir="${TMP_DIR}/cordtui_stage"
  mkdir -p "${stage_dir}" "${BIN_DIR}"
  tar --no-same-owner --no-same-permissions -xzf "${tarball}" -C "${stage_dir}"

  local bin_found cordd_found
  bin_found="$(find "${stage_dir}" -maxdepth 2 -type f -name 'cordtui' | head -n 1 || true)"
  cordd_found="$(find "${stage_dir}" -maxdepth 2 -type f -name 'cordd' | head -n 1 || true)"
  [[ -n "${bin_found}" ]] || die "压缩包 ${asset_name} 中未找到 cordtui 可执行文件。"
  [[ -n "${cordd_found}" ]] || die "压缩包 ${asset_name} 中未找到 cordd 可执行文件。"

  install -m 0755 "${bin_found}" "${CORDTUI_ENTRY}"
  install -m 0755 "${cordd_found}" "${CORDD_ENTRY}"

  CORDTUI_INSTALLED_VER="$("${CORDTUI_ENTRY}" --version 2>&1 | head -n 1)"
  CORDD_INSTALLED_VER="$("${CORDD_ENTRY}" --version 2>&1 | head -n 1 || true)"
  log_info "cordtui 安装并验证成功: ${CORDTUI_INSTALLED_VER}"
  [[ "$CORDTUI_INSTALLED_VER" == "cordtui ${tag#v}" && "$CORDD_INSTALLED_VER" == "cordd ${tag#v}" ]] || die "客户端、守护进程或目标标签版本不一致。"
  record_release "$CORDTUI_ENTRY" "$tag"
  record_release "$CORDD_ENTRY" "$tag"
  log_info "cordd 安装并验证成功: ${CORDD_INSTALLED_VER}"
}

# ---------------------------------------------------------------------------
# 步骤 3：创建用户/目录权限、系统代理钩子与 cordd.service
# ---------------------------------------------------------------------------
write_cordd_service_fallback() {
  local dest="$1"
  cat > "${dest}" <<'EOF'
[Unit]
Description=cordd Daemon for cordtui (Native Concord IPC)
After=network-online.target nftables.service iptables.service
Wants=network-online.target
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
}

install_proxy_hook() {
  if [[ ! -d /etc/profile.d || -L /etc/profile.d ]]; then
    return 0
  fi
  local hook_file="/etc/profile.d/cordtui-proxy-hook.sh"
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] 安装系统级 Bash 代理同步钩子 ${hook_file}（0644, root:root）"
    return 0
  fi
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
  if [ -f "$_cordtui_sys" ]; then
    _cordtui_env="$_cordtui_sys"
  elif [ -f "$_cordtui_prof" ]; then
    _cordtui_env="$_cordtui_prof"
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
  log_info "已安装系统级 Bash 代理同步钩子: ${hook_file}"
}

install_cordd_service() {
  if [[ "${SKIP_SYSTEMD}" -eq 1 ]]; then
    log_info "已指定 --skip-systemd，跳过 cordd.service 安装与启动。"
    return 0
  fi

  local src_file=""
  if [[ -n "${REPO_ROOT}" && -f "${REPO_ROOT}/packaging/systemd/cordd.service" ]]; then
    src_file="${REPO_ROOT}/packaging/systemd/cordd.service"
  fi

  if [[ "${DRY_RUN}" -eq 1 ]]; then
    if [[ -n "${src_file}" ]]; then
      log_info "[DRY-RUN] install -m 0644 ${src_file} ${SYSTEMD_DIR}/cordd.service"
    else
      log_info "[DRY-RUN] 从内嵌模板写入 ${SYSTEMD_DIR}/cordd.service (0644)"
    fi
    log_info "[DRY-RUN] systemctl daemon-reload"
    log_info "[DRY-RUN] systemctl enable --now cordd.service"
    return 0
  fi

  mkdir -p "${SYSTEMD_DIR}"
  if [[ -n "${src_file}" ]]; then
    install -m 0644 "${src_file}" "${SYSTEMD_DIR}/cordd.service"
  else
    write_cordd_service_fallback "${TMP_DIR}/cordd.service"
    install -m 0644 "${TMP_DIR}/cordd.service" "${SYSTEMD_DIR}/cordd.service"
  fi
  log_info "已安装 systemd unit: ${SYSTEMD_DIR}/cordd.service"

  systemctl daemon-reload
  systemctl enable --now cordd.service
  log_info "已启用并启动 cordd.service（Control Socket: ${DAEMON_SOCKET}）。"
}

setup_system() {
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

  # 若通过 sudo 运行，将原始非 root 用户加入 cordtui 组便于日常无 sudo 直连 ctl.sock
  if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]]; then
    if id -nG "${SUDO_USER}" 2>/dev/null | tr ' ' '\n' | grep -qx 'cordtui'; then
      log_info "用户 ${SUDO_USER} 已属于 cordtui 组。"
    else
      log_info "将用户 ${SUDO_USER} 加入 cordtui 组..."
      run_cmd usermod -aG cordtui "${SUDO_USER}"
      ADDED_SUDO_USER_TO_GROUP=1
    fi
  fi

  # 3. 安装系统级 Bash 动态代理同步钩子
  install_proxy_hook

  # 4. 安装并启动 cordd.service
  install_cordd_service
}

# ---------------------------------------------------------------------------
# 步骤 4：极简结束提示
# ---------------------------------------------------------------------------
print_summary() {
  printf '\n============================================================\n'
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    printf 'cordtui 安装演练完成（--dry-run，未对系统做任何更改）\n'
  else
    printf 'cordtui 安装完成！\n'
  fi
  printf '============================================================\n'
  printf '系统架构     : %s\n' "${ARCH}"
  printf 'cordtui 路径 : %s%s\n' "${CORDTUI_ENTRY}" "${CORDTUI_INSTALLED_VER:+ (${CORDTUI_INSTALLED_VER})}"
  printf 'cordd 路径   : %s%s\n' "${CORDD_ENTRY}" "${CORDD_INSTALLED_VER:+ (${CORDD_INSTALLED_VER})}"
  if [[ "${SKIP_CONCORD}" -eq 0 ]]; then
    printf 'concord 路径 : %s%s\n' "${CONCORD_ENTRY}" "${CONCORD_INSTALLED_VER:+ (${CONCORD_INSTALLED_VER})}"
  else
    printf 'concord 状态 : 已跳过 (--skip-concord)\n'
  fi
  printf '控制 Socket  : %s\n' "${DAEMON_SOCKET}"
  printf '\n运行 `cordtui` 开始使用，在「配置」页导入订阅。\n'
  if [[ "${ADDED_SUDO_USER_TO_GROUP:-0}" -eq 1 ]]; then
    printf '提示：已将用户 %s 加入 cordtui 组，请重新登录（或执行 `newgrp cordtui`）后生效。\n' "${SUDO_USER}"
  fi
  printf '\n日常升级与卸载：\n'
  printf '  - 升级 : sudo cordtui upgrade\n'
  printf '  - 卸载 : sudo cordtui uninstall（彻底清理数据可加 --purge）\n'
  printf '\n'
}

# ---------------------------------------------------------------------------
# 主入口
# ---------------------------------------------------------------------------
record_release() {
  local program="$1" tag="$2" digest
  digest="$(sha256sum "$program" | awk '{print $1}')"
  printf '{"tag":"%s","arch":"%s","sha256":"%s"}\n' "$tag" "$ARCH" "$digest" >"${program}.release.json"
  chmod 0644 "${program}.release.json"
}

# 全部目标通过校验之前不接触已安装程序。临时目录中的软链接和加载器在发布时重建。
prepare_install() {
  local BIN_DIR="$TMP_DIR/new" CONCORD_ROOT="$TMP_DIR/core"
  local CONCORD_BIN_DIR="$CONCORD_ROOT/bin" CONCORD_LIB_DIR="$CONCORD_ROOT/lib"
  local CONCORD_ENTRY="$BIN_DIR/concord" CORDTUI_ENTRY="$BIN_DIR/cordtui" CORDD_ENTRY="$BIN_DIR/cordd"
  install_cordtui_and_cordd
  [[ "$CORDTUI_INSTALLED_VER" == 'cordtui '* && "$CORDD_INSTALLED_VER" == "cordd ${CORDTUI_INSTALLED_VER#cordtui }" ]] || die "本地两个程序的版本不匹配。"
  if [[ "$SKIP_CONCORD" -eq 0 ]]; then install_concord; fi
}

# 首装时所有程序先在私有目录校验。发布期间保留已有入口，以便任一移动失败时恢复。
publish_install() (
  local item tmp target backup
  local -a targets=() backups=()
  # 服务账号须能访问新建的程序目录，暂存与备份仍由 mktemp 创建为 0700。
  umask 022
  mkdir -p "$BIN_DIR"
  exec 9<"$BIN_DIR"
  flock -n 9 || die "安装目录正在升级。"
  [[ ! -e "$BIN_DIR/.cordtui-upgrade.json" ]] || die "请先用 cordtui upgrade 恢复未完成的升级。"

  finish_publish() {
    local status=$? pos
    for ((pos=${#targets[@]}-1; pos>=0; pos--)); do
      target="${targets[pos]}"
      backup="${backups[pos]}"
      if ((status != 0)); then
        if [[ -e "$backup/original" || -L "$backup/original" ]]; then
          if [[ -d "$target" && ! -L "$target" ]]; then
            mv -T "$target" "$backup/rejected" || { log_err "请保留并检查 $backup"; continue; }
          fi
          mv -Tf "$backup/original" "$target" || { log_err "请保留并检查 $backup"; continue; }
        elif [[ -e "$backup/absent" ]]; then
          rm -rf "${target:?}"
        fi
      fi
      rm -rf "${backup:?}"
    done
    exit "$status"
  }
  trap finish_publish EXIT

  replace_install() {
    local target="$1" source="$2" area
    area="$(mktemp -d "$(dirname "$target")/.install.XXXXXXXX")"
    targets+=("$target")
    backups+=("$area")
    cp -a "$source" "$area/new"
    if [[ -d "$area/new" && ! -L "$area/new" ]]; then
      find "$area/new" -type d -exec chmod 0755 {} +
      find "$area/new" -type f -exec chmod u=rwX,go=rX {} +
    fi
    if [[ -L "$target" || -f "$target" ]]; then
      ln -P "$target" "$area/original"
    elif [[ -d "$target" && -d "$area/new" ]]; then
      mv -T "$target" "$area/original"
    elif [[ -e "$target" ]]; then
      die "安装目标类型异常。"
    else
      touch "$area/absent"
    fi
    mv -Tf "$area/new" "$target"
  }

  if [[ "$SKIP_CONCORD" -eq 0 ]]; then
    mkdir -p "$CONCORD_ROOT"
    for item in bin lib; do
      [[ -d "$TMP_DIR/core/$item" ]] || continue
      replace_install "$CONCORD_ROOT/$item" "$TMP_DIR/core/$item"
    done
    tmp="$TMP_DIR/permanent-entry"
    if [[ -L "$TMP_DIR/new/concord" ]]; then
      ln -s "$CONCORD_BIN_DIR/concord" "$tmp"
    else
      printf '#!/usr/bin/env bash\nexec "%s" --library-path "%s:%s" "%s/concord" "$@"\n' \
        "$CONCORD_LIB_DIR/ld-musl-$ARCH.so.1" "$CONCORD_LIB_DIR" "$CONCORD_BIN_DIR" "$CONCORD_BIN_DIR" >"$tmp"
      chmod 0755 "$tmp"
    fi
    replace_install "$CONCORD_ENTRY" "$tmp"
    "$CONCORD_ENTRY" --version >/dev/null 2>&1
  fi
  for item in cordd cordtui; do
    if [[ -f "$TMP_DIR/new/$item.release.json" ]]; then
      replace_install "$BIN_DIR/$item.release.json" "$TMP_DIR/new/$item.release.json"
    fi
    replace_install "$BIN_DIR/$item" "$TMP_DIR/new/$item"
    "$BIN_DIR/$item" --version >/dev/null 2>&1
  done
)

main() {
  CONCORD_INSTALLED_VER=""
  CORDTUI_INSTALLED_VER=""
  CORDD_INSTALLED_VER=""
  ADDED_SUDO_USER_TO_GROUP=0

  parse_args "$@"
  detect_repo_root
  check_environment
  detect_arch

  log_info "开始安装 cordtui 与 cordd（架构: ${ARCH}）"
  if [[ "$DRY_RUN" -eq 1 ]]; then
    install_concord
    install_cordtui_and_cordd
  else
    require_cmd flock
    TMP_DIR="$(mktemp -d)"
    prepare_install
    publish_install
  fi
  setup_system
  print_summary
}

if [[ -z "${BASH_SOURCE[0]:-}" || "${BASH_SOURCE[0]}" == "$0" ]]; then main "$@"; fi
