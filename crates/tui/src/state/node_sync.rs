//! 使用跨弹窗的序号隔离已关闭的请求。外部更新不得覆盖未确认的编辑。
use super::{AppState, Effect, ModalState, StatusMessage, t};
use crate::node_sync::{Dialog, NodeAction, Operation, Request, Response, Step};
use cordtui_domain::{BackendError, NodeSource};

impl AppState {
    pub(super) fn open_node_sync(&mut self, index: Option<usize>, effects: &mut Vec<Effect>) {
        let selection = index.and_then(|i| self.profiles.filtered_entries().get(i).copied());
        let targets: Vec<_> = self
            .profiles
            .entries
            .iter()
            .filter(|entry| entry.source_url.is_none())
            .filter(|entry| index.is_none() || selection.is_some_and(|e| e.id == entry.id))
            .map(|entry| NodeSource {
                id: entry.id.clone(),
                name: entry.name.clone(),
            })
            .collect();
        if targets.is_empty() || !self.profiles.store_available {
            self.status = Some(StatusMessage::error(t(
                self.language,
                "请先导入并选择本地 YAML 配置",
                "Import and select a local YAML profile first",
            )));
            return;
        }
        if let Some(i) = index {
            self.profiles.selected = i;
        }
        let open = targets.len() == 1;
        self.modal = Some(ModalState::NodeSync(Box::new(Dialog::new(targets))));
        if open {
            self.node_action(NodeAction::Open, effects);
        }
    }

    pub(super) fn refresh_node_sync(&mut self, effects: &mut Vec<Effect>) {
        if let Some(ModalState::NodeSync(dialog)) = &mut self.modal
            && dialog.needs_refresh
            && dialog.can_refresh()
            && dialog.refresh.is_none()
        {
            self.node_sync_serial = self.node_sync_serial.wrapping_add(1);
            let serial = self.node_sync_serial;
            dialog.needs_refresh = false;
            dialog.refresh = Some(serial);
            effects.push(Effect::NodeSync(Request {
                id: dialog.target.id.clone(),
                serial,
                op: Operation::Get,
            }));
        }
    }

    pub(super) fn receive_node_sync(
        &mut self,
        serial: u64,
        result: Result<Response, BackendError>,
        effects: &mut Vec<Effect>,
    ) {
        let Some(ModalState::NodeSync(dialog)) = &mut self.modal else {
            return;
        };
        if dialog.busy == Some(serial) {
            dialog.accept(result, self.language);
        } else if dialog.refresh == Some(serial) {
            dialog.refresh = None;
            // 同步通知可能来自其他设置或自己的写请求。相同结果保留操作反馈。
            if !dialog.can_refresh() {
                dialog.needs_refresh = true;
            } else if !matches!(&result, Ok(Response::Load(view, sources)) if *view == dialog.current && *sources == dialog.sources)
            {
                let error = dialog.message.take().filter(|m| m.0);
                dialog.accept(result, self.language);
                if error.is_some() && dialog.message.is_none() {
                    dialog.message = Some((
                        true,
                        t(
                            self.language,
                            "未保存，已刷新为最新状态。请重试",
                            "Not saved. Latest state loaded. Retry.",
                        )
                        .into(),
                    ));
                }
            }
        }
        self.refresh_node_sync(effects);
    }

    pub(super) fn node_action(&mut self, action: NodeAction, effects: &mut Vec<Effect>) {
        let Some(ModalState::NodeSync(dialog)) = &mut self.modal else {
            return;
        };
        match dialog.input(action, self.language) {
            Step::Stay => self.refresh_node_sync(effects),
            Step::Close => self.modal = None,
            Step::Request(op) => {
                self.node_sync_serial = self.node_sync_serial.wrapping_add(1);
                let serial = self.node_sync_serial;
                dialog.busy = Some(serial);
                // 主动请求优先。此前发出的只读快照即使晚到也不能覆盖用户的选择。
                if dialog.refresh.take().is_some() {
                    dialog.needs_refresh = true;
                }
                effects.push(Effect::NodeSync(Request {
                    serial,
                    id: dialog.target.id.clone(),
                    op,
                }));
            }
        }
    }
}
