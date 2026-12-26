//! 本地配置的关联草稿只存在于弹窗会话。预览不触发写请求，版本由守护进程校验。
use cordtui_domain::{
    BackendError, NodeBinding, NodeSource, NodeSyncEdit, NodeSyncResult, NodeSyncView,
    ProfileStore, UiLanguage,
};

use crate::i18n::t;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodeAction {
    Back,
    Open,
    Select(usize),
    Click(usize),
    ToggleAt(usize),
    Move(isize),
    Home,
    End,
    Search,
    Text(char),
    Erase,
    Clear,
    Toggle,
    Pause,
    One,
    All,
    Sources,
    Promote,
    Demote,
    Unlink,
    Apply,
    Confirm,
    Focus,
    Reload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    Get,
    Preview(Vec<String>),
    Names(String),
    Save(NodeSyncEdit),
    Run(Option<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: String,
    pub serial: u64,
    pub op: Operation,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Load(NodeSyncView, Vec<NodeSource>),
    Preview(NodeSyncView),
    Names(String, Vec<String>),
    Done(NodeSyncResult),
}

impl Request {
    pub async fn perform(self, store: &dyn ProfileStore) -> Result<Response, BackendError> {
        match self.op {
            Operation::Get => {
                let view = store.node_sync_view(&self.id, None).await?;
                let sources = store.node_sync_sources(None, 0, 1).await?.sources;
                Ok(Response::Load(view, sources))
            }
            Operation::Preview(ids) => Ok(Response::Preview(
                store.node_sync_view(&self.id, Some(ids)).await?,
            )),
            Operation::Save(edit) => {
                Ok(Response::Done(store.save_node_sync(&self.id, edit).await?))
            }
            Operation::Run(name) => Ok(Response::Done(store.run_node_sync(&self.id, name).await?)),
            Operation::Names(source) => {
                let mut nodes = Vec::new();
                loop {
                    let page = store
                        .node_sync_sources(Some(source.clone()), nodes.len(), 512)
                        .await?;
                    if page.offset != nodes.len()
                        || page.nodes.is_empty() && page.total > nodes.len()
                    {
                        return Err(BackendError::Protocol {
                            message: "Node list changed. Refresh and try again".into(),
                        });
                    }
                    nodes.extend(page.nodes);
                    if nodes.len() >= page.total {
                        break;
                    }
                }
                Ok(Response::Names(source, nodes))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Targets,
    Sources,
    List,
    AliasSource,
    Upstream,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Cursor {
    pub selected: usize,
    pub filter: String,
    pub searching: bool,
    pub rows: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub(crate) targets: Vec<NodeSource>,
    pub(crate) target: NodeSource,
    pub(crate) sources: Vec<NodeSource>,
    pub(crate) order: Vec<String>,
    pub(crate) stage: Stage,
    pub(crate) current: NodeSyncView,
    pub(crate) draft: Option<NodeSyncView>,
    pub(crate) picking: String,
    pub(crate) upstream: Vec<String>,
    pub(crate) cursor: Cursor,
    previous: Cursor,
    pub(crate) confirming: bool,
    pub(crate) affirmative: bool,
    pub(crate) confirm_scroll: usize,
    pub(crate) discard: bool,
    undo_unlink: bool,
    pub(crate) busy: Option<u64>,
    pub(crate) refresh: Option<u64>,
    pub(crate) needs_refresh: bool,
    pub(crate) message: Option<(bool, String)>,
}

impl Dialog {
    pub(crate) fn new(targets: Vec<NodeSource>) -> Self {
        let mut dialog = Self {
            targets,
            target: NodeSource {
                id: String::new(),
                name: String::new(),
            },
            sources: Vec::new(),
            order: Vec::new(),
            stage: Stage::Targets,
            current: NodeSyncView::default(),
            draft: None,
            picking: String::new(),
            upstream: Vec::new(),
            cursor: Cursor::default(),
            previous: Cursor::default(),
            confirming: false,
            affirmative: false,
            confirm_scroll: 0,
            discard: false,
            undo_unlink: false,
            busy: None,
            refresh: None,
            needs_refresh: false,
            message: None,
        };
        dialog.rebuild();
        dialog
    }

    pub(crate) fn view(&self) -> &NodeSyncView {
        self.draft.as_ref().unwrap_or(&self.current)
    }

    pub(crate) fn source_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.sources
            .iter()
            .find(|s| s.id == id)
            .map_or(id, |s| s.name.as_str())
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        self.cursor.rows.get(self.cursor.selected).copied()
    }

    pub(crate) fn name(&self, i: usize) -> &str {
        match self.stage {
            Stage::Targets => &self.targets[i].name,
            Stage::Sources => &self.sources[i].name,
            Stage::List => &self.view().local_nodes[i],
            Stage::AliasSource => self.source_name(&self.view().sync.sources[i]),
            Stage::Upstream => &self.upstream[i],
        }
    }

    pub(crate) fn local(&self) -> Option<&str> {
        let cursor = if self.stage == Stage::List {
            &self.cursor
        } else {
            &self.previous
        };
        cursor
            .rows
            .get(cursor.selected)
            .and_then(|i| self.view().local_nodes.get(*i))
            .map(String::as_str)
    }

    pub(crate) fn can_refresh(&self) -> bool {
        self.stage == Stage::List
            && !self.current.id.is_empty()
            && self.busy.is_none()
            && self.draft.is_none()
            && !self.confirming
            && !self.cursor.searching
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if self.cursor.searching && self.busy.is_none() {
            for c in text.chars().filter(|c| !c.is_control()) {
                if self.cursor.filter.len() + c.len_utf8() > 512 {
                    break;
                }
                self.cursor.filter.push(c);
            }
            self.cursor.selected = 0;
            self.rebuild();
        }
    }

    fn rebuild(&mut self) {
        let len = match self.stage {
            Stage::Targets => self.targets.len(),
            Stage::Sources => self.sources.len(),
            Stage::List => self.view().local_nodes.len(),
            Stage::AliasSource => self.view().sync.sources.len(),
            Stage::Upstream => self.upstream.len(),
        };
        let query = self.cursor.filter.to_lowercase();
        self.cursor.rows = (0..len)
            .filter(|i| {
                if query.is_empty() {
                    return true;
                }
                let name = self.name(*i);
                name.to_lowercase().contains(&query)
                    || self.stage == Stage::List
                        && self.view().sync.bindings.get(name).is_some_and(|b| {
                            b.upstream.to_lowercase().contains(&query)
                                || self
                                    .source_name(&b.source_id)
                                    .to_lowercase()
                                    .contains(&query)
                        })
            })
            .collect();
        self.cursor.selected = self
            .cursor
            .selected
            .min(self.cursor.rows.len().saturating_sub(1));
    }

    fn enter(&mut self, stage: Stage) {
        self.stage = stage;
        self.cursor = Cursor::default();
        self.rebuild();
    }

    fn manage_sources(&mut self) {
        self.draft = None;
        self.order = self.current.sync.sources.clone();
        self.sort_sources(None);
        self.enter(Stage::Sources);
    }

    fn sort_sources(&mut self, keep: Option<&str>) {
        self.sources.sort_by_key(|s| {
            self.order
                .iter()
                .position(|id| *id == s.id)
                .unwrap_or(usize::MAX)
        });
        if let Some(id) = keep {
            self.rebuild();
            self.cursor.selected = self
                .cursor
                .rows
                .iter()
                .position(|i| self.sources[*i].id == id)
                .unwrap_or(0);
        }
    }

    fn back_to_list(&mut self) {
        self.stage = Stage::List;
        self.cursor = std::mem::take(&mut self.previous);
        self.upstream.clear();
        self.rebuild();
    }

    fn invalid(&mut self, message: &str) {
        self.message = Some((true, message.into()));
    }

    pub(crate) fn accept(&mut self, result: Result<Response, BackendError>, lang: UiLanguage) {
        self.busy = None;
        self.message = None;
        match result {
            Err(err) => {
                let error = match &err {
                    BackendError::Rejected { code: Some(c), .. } if c == "queue_full" => t(
                        lang,
                        "操作过多，本次未提交，请稍后重试",
                        "Queue full. Changes not submitted. Retry shortly.",
                    )
                    .into(),
                    BackendError::Unsupported(_) => t(
                        lang,
                        "请先升级 cordd 至 0.1.1 或更新版本",
                        "Upgrade cordd to 0.1.1 or newer",
                    )
                    .into(),
                    BackendError::Rejected { code: Some(c), .. } if c == "stale_node_sync" => t(
                        lang,
                        "配置已变化，按 r 刷新后重新预览",
                        "Profile changed. Press r to refresh the preview",
                    )
                    .into(),
                    BackendError::Rejected { code: Some(c), .. } if c == "proxy_quarantined" => t(
                        lang,
                        "节点被内核隔离，已恢复原配置",
                        "Concord quarantined a node. Original restored",
                    )
                    .into(),
                    BackendError::Rejected { message, .. }
                        if message.contains("Duplicate local") =>
                    {
                        t(
                            lang,
                            "本地有重名节点，请先修正名称",
                            "Rename duplicate local nodes before syncing",
                        )
                        .into()
                    }
                    BackendError::Rejected { message, .. } if message.contains("Unsafe node") => t(
                        lang,
                        "无法安全替换，请先展开节点锚点、合并键或块标量",
                        "Expand aliases, merges and block scalars first",
                    )
                    .into(),
                    BackendError::Rejected { message, .. }
                        if message.contains("existing local profile") =>
                    {
                        t(
                            lang,
                            "本地配置已删除，请返回配置页",
                            "Local profile removed. Return to Profiles.",
                        )
                        .into()
                    }
                    BackendError::Rejected { message, .. }
                        if message.contains("existing remote subscription")
                            || message.contains("Managed profile missing") =>
                    {
                        t(
                            lang,
                            "来源已变化，按 r 刷新并重新选择",
                            "Source changed. Press r to reload and reselect.",
                        )
                        .into()
                    }
                    BackendError::Rejected { message, .. }
                        if message.contains("Too many node names") =>
                    {
                        t(
                            lang,
                            "节点数量超出限制，请拆分配置",
                            "Too many nodes. Split the profile.",
                        )
                        .into()
                    }
                    BackendError::Unreachable { .. }
                    | BackendError::Timeout { .. }
                    | BackendError::StreamClosed { .. } => t(
                        lang,
                        "连接中断，按 r 重新核对状态",
                        "Connection lost. Press r to recheck state.",
                    )
                    .into(),
                    BackendError::Rejected { message, .. } if lang == UiLanguage::EnUs => {
                        message.clone()
                    }
                    _ if lang == UiLanguage::EnUs => err.to_string(),
                    _ => "同步未确认，请检查配置或服务状态后刷新".into(),
                };
                self.invalid(&error);
            }
            Ok(Response::Load(view, sources)) => {
                let key = self.local().map(str::to_owned);
                self.current = view;
                self.sources = sources;
                self.draft = None;
                if self.stage == Stage::List {
                    self.rebuild();
                } else {
                    self.enter(Stage::List);
                }
                if let Some(name) = key
                    && let Some(i) = self
                        .cursor
                        .rows
                        .iter()
                        .position(|i| self.current.local_nodes[*i] == name)
                {
                    self.cursor.selected = i;
                }
                if self.current.sync.sources.is_empty() && !self.current.local_nodes.is_empty() {
                    self.manage_sources();
                }
            }
            Ok(Response::Preview(mut view)) => {
                if self.current.sync.sources.is_empty() {
                    view.sync.enabled = true;
                }
                if view.sync.sources.is_empty() {
                    view.sync.enabled = false;
                }
                self.draft = Some(view);
                self.enter(Stage::List);
            }
            Ok(Response::Names(id, nodes)) => {
                self.picking = id;
                self.upstream = nodes;
                self.enter(Stage::Upstream);
                if let Some(b) = self
                    .local()
                    .and_then(|name| self.view().sync.bindings.get(name))
                    && b.source_id == self.picking
                    && let Some(i) = self.upstream.iter().position(|n| *n == b.upstream)
                {
                    self.cursor.selected = i;
                }
            }
            Ok(Response::Done(result)) => {
                let stats = result.stats;
                self.current = result.view;
                self.draft = None;
                self.stage = Stage::List;
                self.rebuild();
                self.message = Some((
                    false,
                    match lang {
                        UiLanguage::ZhCn => format!(
                            "已保存 · 更新 {}  未变 {}  缺失 {}  跳过 {}",
                            stats.updated, stats.unchanged, stats.missing, stats.skipped
                        ),
                        UiLanguage::EnUs => format!(
                            "Saved · {} updated  {} same  {} missing  {} skipped",
                            stats.updated, stats.unchanged, stats.missing, stats.skipped
                        ),
                    },
                ));
            }
        }
    }

    fn prepare_confirmation(&mut self) {
        self.confirm_scroll = 0;
        self.undo_unlink = false;
        self.discard = false;
        self.confirming = true;
        self.affirmative = false;
        self.cursor.searching = false;
    }

    fn save(&self, confirm_unlink: bool) -> Operation {
        let view = self.view();
        Operation::Save(NodeSyncEdit {
            version: view.version.clone(),
            sync: view.sync.clone(),
            confirm_unlink,
        })
    }

    pub(crate) fn input(&mut self, action: NodeAction, lang: UiLanguage) -> Step {
        use NodeAction::*;
        if self.busy.is_some() {
            return if action == Back {
                Step::Close
            } else {
                Step::Stay
            };
        }
        if self.confirming {
            match action {
                Confirm | Open if action == Confirm || self.affirmative => {
                    self.confirming = false;
                    return Step::Request(if self.discard {
                        Operation::Get
                    } else {
                        self.save(true)
                    });
                }
                Back | Open => {
                    self.confirming = false;
                    if self.undo_unlink {
                        self.draft = None;
                        self.rebuild();
                    }
                }
                Focus => self.affirmative = !self.affirmative,
                Move(delta) => {
                    self.confirm_scroll = self
                        .confirm_scroll
                        .saturating_add_signed(delta)
                        .min(self.view().unlinked.len().saturating_sub(1))
                }
                Home => self.confirm_scroll = 0,
                End => self.confirm_scroll = self.view().unlinked.len().saturating_sub(1),
                _ => {}
            }
            return Step::Stay;
        }
        if self.stage == Stage::List
            && self.current.id.is_empty()
            && !matches!(action, Back | Reload)
        {
            return Step::Stay;
        }
        self.message = None;
        let selected = self.selected();
        match action {
            Back if self.cursor.searching || !self.cursor.filter.is_empty() => {
                self.cursor.searching = false;
                self.cursor.filter.clear();
                self.rebuild();
                if let Some(i) = selected {
                    self.cursor.selected = i;
                }
            }
            Back => match self.stage {
                Stage::Upstream => self.enter(Stage::AliasSource),
                Stage::AliasSource => self.back_to_list(),
                Stage::Sources if !self.current.sync.sources.is_empty() => self.enter(Stage::List),
                Stage::List if self.draft.is_some() => {
                    self.draft = None;
                    if self.current.sync.sources.is_empty() {
                        self.enter(Stage::Sources);
                    } else {
                        self.rebuild();
                    }
                }
                _ => return Step::Close,
            },
            Reload if self.draft.is_some() => {
                self.prepare_confirmation();
                self.discard = true;
            }
            Reload if !self.target.id.is_empty() => return Step::Request(Operation::Get),
            Move(step) => {
                self.cursor.selected = self
                    .cursor
                    .selected
                    .saturating_add_signed(step)
                    .min(self.cursor.rows.len().saturating_sub(1))
            }
            Home => self.cursor.selected = 0,
            End => self.cursor.selected = self.cursor.rows.len().saturating_sub(1),
            Search => self.cursor.searching = !self.cursor.searching,
            Clear => {
                self.cursor.filter.clear();
                self.rebuild();
            }
            Text(_) | Erase if self.cursor.searching => {
                match action {
                    Text(c)
                        if !c.is_control() && self.cursor.filter.len() + c.len_utf8() <= 512 =>
                    {
                        self.cursor.filter.push(c)
                    }
                    Erase => {
                        self.cursor.filter.pop();
                    }
                    _ => {}
                }
                self.cursor.selected = 0;
                self.rebuild();
            }
            Select(row) | Click(row) | ToggleAt(row) if row < self.cursor.rows.len() => {
                self.cursor.selected = row;
                self.cursor.searching = false;
                if matches!(action, Click(_) | ToggleAt(_)) {
                    return self.input(
                        if self.stage == Stage::Sources || matches!(action, ToggleAt(_)) {
                            Toggle
                        } else {
                            Open
                        },
                        lang,
                    );
                }
            }
            Open if self.cursor.searching => self.cursor.searching = false,
            Open if self.stage == Stage::Sources => {
                if self.order.is_empty() && self.current.sync.sources.is_empty() {
                    self.invalid(t(
                        lang,
                        "请先选择远程订阅",
                        "Select at least one subscription",
                    ));
                } else {
                    return Step::Request(Operation::Preview(self.order.clone()));
                }
            }
            Open => {
                if let Some(i) = selected {
                    match self.stage {
                        Stage::Targets => {
                            self.target = self.targets[i].clone();
                            self.enter(Stage::List);
                            return Step::Request(Operation::Get);
                        }
                        Stage::List => {
                            if self.view().sync.sources.is_empty() {
                                self.manage_sources();
                            } else {
                                self.previous = std::mem::take(&mut self.cursor);
                                self.enter(Stage::AliasSource);
                            }
                        }
                        Stage::AliasSource => {
                            return Step::Request(Operation::Names(
                                self.view().sync.sources[i].clone(),
                            ));
                        }
                        Stage::Upstream => {
                            if let Some(local) = self.local().map(str::to_owned) {
                                let mut next = NodeBinding::new(
                                    self.picking.clone(),
                                    self.upstream[i].clone(),
                                );
                                if let Some(old) = self.view().sync.bindings.get(&local) {
                                    next.enabled = old.enabled;
                                }
                                let view = self.draft.get_or_insert_with(|| self.current.clone());
                                view.unlinked.retain(|name| name != &local);
                                view.edit_binding(&local, Some(next));
                            }
                            self.back_to_list();
                        }
                        _ => {}
                    }
                }
            }
            Toggle | Promote | Demote if self.stage == Stage::Sources => {
                if let Some(i) = selected {
                    let id = self.sources[i].id.clone();
                    let mut keep = Some(id.as_str());
                    if let Some(pos) = self.order.iter().position(|s| s == &id) {
                        match action {
                            Toggle => {
                                self.order.remove(pos);
                            }
                            Promote if pos > 0 => self.order.swap(pos, pos - 1),
                            Demote if pos + 1 < self.order.len() => self.order.swap(pos, pos + 1),
                            _ => {}
                        }
                    } else if action == Toggle {
                        self.order.push(id.clone());
                        keep = None;
                    }
                    self.sort_sources(keep);
                    if keep.is_none() {
                        self.rebuild();
                        if self.cursor.filter.is_empty() {
                            self.cursor.selected = self
                                .order
                                .len()
                                .min(self.cursor.rows.len().saturating_sub(1));
                        }
                    }
                }
            }
            Sources if self.stage == Stage::List && self.draft.is_none() => self.manage_sources(),
            Pause if self.stage == Stage::List && !self.view().sync.sources.is_empty() => {
                if let Some(draft) = &mut self.draft {
                    draft.sync.enabled = !draft.sync.enabled;
                } else {
                    let mut sync = self.current.sync.clone();
                    sync.enabled = !sync.enabled;
                    return Step::Request(Operation::Save(NodeSyncEdit {
                        sync,
                        version: self.current.version.clone(),
                        confirm_unlink: false,
                    }));
                }
            }
            All if self.stage == Stage::List && self.draft.is_none() => {
                return Step::Request(Operation::Run(None));
            }
            Apply if self.stage == Stage::List && self.draft.is_some() => {
                self.prepare_confirmation()
            }
            Toggle | One | Unlink if self.stage == Stage::List => {
                if let Some(local) = self.local().map(str::to_owned) {
                    if !self.view().sync.bindings.contains_key(&local) {
                        self.invalid(t(
                            lang,
                            "尚未关联，按 Enter 选择来源",
                            "Not linked. Press Enter to choose a source",
                        ));
                    } else if action == One && self.draft.is_none() {
                        return Step::Request(Operation::Run(Some(local)));
                    } else if action == Unlink {
                        let daily = self.draft.is_none();
                        let view = self.draft.get_or_insert_with(|| self.current.clone());
                        view.edit_binding(&local, None);
                        if self.current.sync.bindings.contains_key(&local)
                            && !view.unlinked.contains(&local)
                        {
                            view.unlinked.push(local);
                        }
                        if daily {
                            self.prepare_confirmation();
                            self.undo_unlink = true;
                        }
                    } else if action == Toggle {
                        if let Some(draft) = &mut self.draft {
                            if let Some(binding) = draft.sync.bindings.get_mut(&local) {
                                binding.enabled = !binding.enabled;
                            }
                        } else {
                            let mut sync = self.current.sync.clone();
                            if let Some(binding) = sync.bindings.get_mut(&local) {
                                binding.enabled = !binding.enabled;
                            }
                            return Step::Request(Operation::Save(NodeSyncEdit {
                                sync,
                                version: self.current.version.clone(),
                                confirm_unlink: false,
                            }));
                        }
                    }
                }
            }
            _ => {}
        }
        Step::Stay
    }
}

pub(crate) enum Step {
    Close,
    Stay,
    Request(Operation),
}

#[cfg(test)]
mod tests {
    use super::*;
    use NodeAction::*;

    fn item(name: &str) -> NodeSource {
        NodeSource {
            id: name.into(),
            name: name.into(),
        }
    }
    fn fixture() -> Dialog {
        let mut dialog = Dialog::new(vec![item("Local")]);
        dialog.input(Open, UiLanguage::ZhCn);
        let view = NodeSyncView {
            id: "Local".into(),
            local_nodes: vec!["Line".into(), "Other".into()],
            version: "1".into(),
            ..Default::default()
        };
        dialog.accept(
            Ok(Response::Load(view, vec![item("A"), item("B")])),
            UiLanguage::ZhCn,
        );
        dialog
    }

    #[test]
    fn sources_can_be_reordered_and_preview_is_not_a_write() {
        let mut d = fixture();
        let lang = UiLanguage::EnUs;
        assert_eq!(d.stage, Stage::Sources);
        assert!(matches!(d.input(Open, lang), Step::Stay));
        assert!(d.message.as_ref().is_some_and(|m| m.0));
        for action in [Toggle, Toggle, Promote] {
            d.input(action, lang);
        }
        assert_eq!(d.order, ["B", "A"]);
        assert!(
            matches!(d.input(Open,lang),Step::Request(Operation::Preview(ids)) if ids==d.order)
        );
        let mut draft = d.current.clone();
        draft.sync.sources = d.order.clone();
        d.accept(Ok(Response::Preview(draft)), lang);
        d.input(Apply, lang);
        assert!(d.confirming && !d.affirmative);
        assert!(matches!(d.input(Open, lang), Step::Stay));
        assert!(matches!(d.input(Back, lang), Step::Stay));
        assert_eq!(d.stage, Stage::Sources);
        assert_eq!(d.order, ["B", "A"]);
        assert!(d.draft.is_none() && d.current.sync.sources.is_empty());
    }

    #[test]
    fn stale_edit_and_cancelled_unlink_keep_last_confirmed_state() {
        let mut d = fixture();
        let lang = UiLanguage::ZhCn;
        d.current.sync.sources.push("A".into());
        d.current
            .edit_binding("Line", Some(NodeBinding::new("A".into(), "Upper".into())));
        d.enter(Stage::List);
        d.input(Unlink, lang);
        assert!(d.confirming && d.view().unlinked == ["Line"]);
        d.input(Back, lang);
        assert!(d.view().sync.bindings.contains_key("Line") && d.draft.is_none());
        d.input(Unlink, lang);
        assert!(
            matches!(d.input(Confirm,lang),Step::Request(Operation::Save(edit)) if edit.confirm_unlink)
        );
        d.accept(
            Err(BackendError::Rejected {
                status: Some(409),
                code: Some("stale_node_sync".into()),
                message: String::new(),
            }),
            lang,
        );
        assert!(d.draft.is_some() && !d.can_refresh());
        assert!(
            d.message
                .as_ref()
                .is_some_and(|m| m.0 && m.1.contains("刷新"))
        );
        d.input(Reload, lang);
        d.input(Back, lang);
        assert!(d.draft.is_some());
        d.input(Reload, lang);
        assert!(matches!(
            d.input(Confirm, lang),
            Step::Request(Operation::Get)
        ));
        assert!(d.current.sync.bindings.contains_key("Line"));
    }
}
