#!/usr/bin/env bash
# cordtui 安全一键卸载脚本（默认保留配置与订阅数据，传入 --purge 方可彻底清除）

set -euo pipefail

# ---------------------------------------------------------------------------
# 全局默认参数
# ---------------------------------------------------------------------------
MODE="auto"
PURGE=0
KEEP_CONCORD=0
ASSUME_YES=0
DRY_RUN=0
TMP_DIR=""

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
# 帮助与参数解析
# ---------------------------------------------------------------------------
usage() {
  cat <<'EOF'
用法: uninstall.sh [选项]

安全卸载 cordtui、concord 内核与 systemd 服务；默认保留用户配置与订阅数据，防止误删。

选项:
  --mode <system|user|auto>  指定卸载模式（默认: auto，自动检测系统级/用户级安装）
  --purge                    彻底清理：连同配置目录、订阅数据、日志目录与 cordtui 系统用户/组一并删除
  --keep-concord             保留 concord 可执行文件与运行库目录（仅卸载 cordtui 与服务）
  --yes, -y                  跳过 --purge 的交互式二次确认
  --dry-run                  演练模式：仅打印将执行的操作，不实际删除任何文件
  -h, --help                 显示本帮助信息

示例:
  # 默认安全卸载（保留配置与订阅数据）
  sudo ./scripts/uninstall.sh

  # 彻底卸载系统级部署（含配置、订阅与系统用户）
  sudo ./scripts/uninstall.sh --mode system --purge

  # 彻底卸载单用户部署（跳过确认）
  ./scripts/uninstall.sh --mode user --purge --yes

  # 演练系统级彻底卸载
  ./scripts/uninstall.sh --mode system --purge --yes --dry-run
EOF
}

parse_args() {
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --mode)
        [[ $# -ge 2 ]] || die "参数 --mode 缺少取值（需为 system、user 或 auto）"
        MODE="$2"
        shift 2
        ;;
      --mode=*)
        MODE="${1#*=}"
        shift
        ;;
      --purge)
        PURGE=1
        shift
        ;;
      --keep-concord)
        KEEP_CONCORD=1
        shift
        ;;
      --yes|-y)
        ASSUME_YES=1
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

  case "${MODE}" in
    system|user|auto) ;;
    *) die "不支持的 --mode 取值 '${MODE}'，仅支持 system、user 或 auto。" ;;
  esac
}

# ---------------------------------------------------------------------------
# 自动检测部署模式
# ---------------------------------------------------------------------------
has_system_install() {
  [[ -e /usr/local/bin/cordtui \
    || -e /etc/systemd/system/concord.service \
    || -e /etc/systemd/system/cordtui-update.service \
    || -e /etc/systemd/system/cordtui-update.timer \
    || -d /etc/cordtui \
    || -d /var/lib/cordtui \
    || -d /opt/concord ]]
}

has_user_install() {
  local xdg_cfg="${XDG_CONFIG_HOME:-${HOME}/.config}"
  local xdg_state="${XDG_STATE_HOME:-${HOME}/.local/state}"
  local xdg_data="${XDG_DATA_HOME:-${HOME}/.local/share}"
  [[ -e "${HOME}/.local/bin/cordtui" \
    || -d "${xdg_cfg}/cordtui" \
    || -d "${xdg_state}/cordtui" \
    || -d "${xdg_data}/cordtui" ]]
}

resolve_mode() {
  if [[ "${MODE}" == "auto" ]]; then
    local sys_found=0 user_found=0
    has_system_install && sys_found=1
    has_user_install && user_found=1

    if [[ "${sys_found}" -eq 1 && "${user_found}" -eq 0 ]]; then
      MODE="system"
    elif [[ "${user_found}" -eq 1 && "${sys_found}" -eq 0 ]]; then
      MODE="user"
    elif [[ "${EUID}" -eq 0 ]]; then
      MODE="system"
    elif [[ "${user_found}" -eq 1 ]]; then
      MODE="user"
    else
      MODE="user"
    fi
    log_info "自动检测卸载模式: ${MODE}"
  fi

  if [[ "${MODE}" == "system" && "${EUID}" -ne 0 && "${DRY_RUN}" -eq 0 ]]; then
    die "卸载 system 模式部署需要 root 权限，请使用 sudo 重新运行（或传入 --mode user）。"
  fi
}

confirm_purge() {
  [[ "${PURGE}" -eq 1 ]] || return 0
  [[ "${DRY_RUN}" -eq 0 ]] || return 0
  [[ "${ASSUME_YES}" -eq 0 ]] || return 0

  printf '\n[警告] 您指定了 --purge，以下配置与数据将被永久删除且无法恢复：\n'
  if [[ "${MODE}" == "system" ]]; then
    printf '  - /etc/cordtui\n'
    printf '  - /var/lib/cordtui\n'
    printf '  - 系统用户/组 cordtui\n'
  else
    printf '  - %s/cordtui\n' "${XDG_CONFIG_HOME:-${HOME}/.config}"
    printf '  - %s/cordtui\n' "${XDG_STATE_HOME:-${HOME}/.local/state}"
    printf '  - %s/cordtui\n' "${XDG_DATA_HOME:-${HOME}/.local/share}"
  fi

  if [[ ! -t 0 ]]; then
    die "非交互式终端下执行 --purge 需显式传入 --yes 确认。"
  fi

  local answer=""
  printf '确认永久删除以上数据？[y/N] '
  read -r answer || true
  case "${answer}" in
    y|Y|yes|YES) ;;
    *)
      log_info "已取消卸载。"
      exit 0
      ;;
  esac
}

remove_path_if_exists() {
  local target="$1"
  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "[DRY-RUN] rm -rf ${target}"
    return 0
  fi
  if [[ -e "${target}" || -L "${target}" ]]; then
    rm -rf "${target}"
    log_info "已删除: ${target}"
  fi
}

# ---------------------------------------------------------------------------
# 系统级卸载流程
# ---------------------------------------------------------------------------
uninstall_system() {
  local unit
  local -a units=(cordtui-update.timer cordtui-update.service concord.service)

  # 1. 停止并禁用 systemd 服务与定时器（忽略不存在项）
  if command -v systemctl >/dev/null 2>&1; then
    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] systemctl disable --now cordtui-update.timer cordtui-update.service concord.service"
    elif [[ -d /run/systemd/system ]]; then
      for unit in "${units[@]}"; do
        systemctl disable --now "${unit}" >/dev/null 2>&1 || true
      done
      log_info "已停止并禁用相关 systemd 服务（如存在）。"
    else
      log_warn "当前环境未以 systemd 作为 PID 1 运行，跳过 systemctl disable --now。"
    fi
  fi

  for unit in "${units[@]}"; do
    remove_path_if_exists "/etc/systemd/system/${unit}"
  done

  if command -v systemctl >/dev/null 2>&1; then
    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] systemctl daemon-reload"
      log_info "[DRY-RUN] systemctl reset-failed"
    elif [[ -d /run/systemd/system ]]; then
      systemctl daemon-reload || true
      systemctl reset-failed >/dev/null 2>&1 || true
      log_info "已刷新 systemd 配置（daemon-reload）。"
    fi
  fi

  # 2. 删除可执行文件
  remove_path_if_exists "/usr/local/bin/cordtui"

  if [[ "${KEEP_CONCORD}" -eq 1 ]]; then
    log_info "已指定 --keep-concord，保留 /usr/local/bin/concord 与 /opt/concord。"
  else
    remove_path_if_exists "/usr/local/bin/concord"
    remove_path_if_exists "/opt/concord"
  fi

  # 3. 按 --purge 决定是否删除配置目录、状态目录与系统用户/组
  if [[ "${PURGE}" -eq 1 ]]; then
    remove_path_if_exists "/etc/cordtui"
    remove_path_if_exists "/var/lib/cordtui"

    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] userdel cordtui && groupdel cordtui（如存在）"
    else
      if id -u cordtui >/dev/null 2>&1; then
        userdel cordtui >/dev/null 2>&1 || log_warn "未能删除系统用户 cordtui，请确认无残留进程后手动执行 userdel cordtui。"
        log_info "已移除系统用户: cordtui"
      fi
      if getent group cordtui >/dev/null 2>&1; then
        groupdel cordtui >/dev/null 2>&1 || true
        log_info "已移除系统用户组: cordtui"
      fi
    fi
  else
    log_info "未指定 --purge，已保留配置与订阅数据目录："
    printf '  - /etc/cordtui\n'
    printf '  - /var/lib/cordtui\n'
    printf '  - 系统用户/组 cordtui\n'
    log_info "如需彻底清除，请附加 --purge 重新执行。"
  fi
}

# ---------------------------------------------------------------------------
# 单用户卸载流程
# ---------------------------------------------------------------------------
uninstall_user() {
  local xdg_cfg="${XDG_CONFIG_HOME:-${HOME}/.config}"
  local xdg_state="${XDG_STATE_HOME:-${HOME}/.local/state}"
  local xdg_data="${XDG_DATA_HOME:-${HOME}/.local/share}"
  local cfg_dir="${xdg_cfg}/cordtui"
  local state_dir="${xdg_state}/cordtui"
  local data_dir="${xdg_data}/cordtui"

  # 1. 仅尝试停止归属当前用户配置路径的后台 concord 进程，避免误伤其他进程
  if command -v pgrep >/dev/null 2>&1; then
    if [[ "${DRY_RUN}" -eq 1 ]]; then
      log_info "[DRY-RUN] 检查并停止当前用户关联 ${cfg_dir} 的后台 concord 进程"
    else
      local pids=""
      pids="$(pgrep -u "$(id -u)" -f "concord run.*${cfg_dir}" 2>/dev/null || true)"
      if [[ -n "${pids}" ]]; then
        # shellcheck disable=SC2086
        kill ${pids} 2>/dev/null || true
        log_info "已向当前用户的后台 concord 进程发送终止信号。"
      fi
    fi
  fi

  # 2. 删除可执行文件
  remove_path_if_exists "${HOME}/.local/bin/cordtui"

  if [[ "${KEEP_CONCORD}" -eq 1 ]]; then
    log_info "已指定 --keep-concord，保留 ${HOME}/.local/bin/concord 与 ${data_dir}/concord。"
  else
    remove_path_if_exists "${HOME}/.local/bin/concord"
    remove_path_if_exists "${data_dir}/concord"
    if [[ "${DRY_RUN}" -eq 0 && -d "${data_dir}" ]]; then
      rmdir "${data_dir}" 2>/dev/null || true
    fi
  fi

  # 3. 按 --purge 决定是否删除用户级配置、订阅与日志目录
  if [[ "${PURGE}" -eq 1 ]]; then
    remove_path_if_exists "${cfg_dir}"
    remove_path_if_exists "${state_dir}"
    if [[ "${KEEP_CONCORD}" -eq 0 ]]; then
      remove_path_if_exists "${data_dir}"
    fi
  else
    log_info "未指定 --purge，已保留用户配置与状态目录："
    printf '  - %s\n' "${cfg_dir}"
    printf '  - %s\n' "${state_dir}"
    log_info "如需彻底清除，请附加 --purge 重新执行。"
  fi
}

# ---------------------------------------------------------------------------
# 主入口
# ---------------------------------------------------------------------------
main() {
  parse_args "$@"
  TMP_DIR="$(mktemp -d)"

  resolve_mode
  confirm_purge

  log_info "开始卸载 cordtui（模式: ${MODE}，purge: ${PURGE}，keep-concord: ${KEEP_CONCORD}）"
  if [[ "${MODE}" == "system" ]]; then
    uninstall_system
  else
    uninstall_user
  fi

  if [[ "${DRY_RUN}" -eq 1 ]]; then
    log_info "卸载演练完成（--dry-run，未删除任何文件）。"
  else
    log_info "cordtui 卸载完成。"
  fi
}

main "$@"
