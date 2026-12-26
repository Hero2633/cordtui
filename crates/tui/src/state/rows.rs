//! 列表只保存当前筛选条件对应的行号。源数据可变借用前作废索引，避免点到旧位置。
use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, OnceLock};

use cordtui_domain::{
    ConnectionItem, ConnectionSnapshot, ConnectionSortField, ProxyCatalog, ProxyIndex,
    ProxyMemberView, ProxySortOrder,
};

use super::{ConnectionsState, ProxiesState};

#[derive(Debug)]
pub struct Indexed<T, I> {
    data: T,
    index: RefCell<Option<Arc<I>>>,
}

impl<T: Clone, I> Clone for Indexed<T, I> {
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            index: self.index.clone(),
        }
    }
}

impl<T: Default, I> Default for Indexed<T, I> {
    fn default() -> Self {
        T::default().into()
    }
}

impl<T, I> From<T> for Indexed<T, I> {
    fn from(data: T) -> Self {
        Self {
            data,
            index: RefCell::default(),
        }
    }
}

impl<T, I> Deref for Indexed<T, I> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.data
    }
}

impl<T, I> DerefMut for Indexed<T, I> {
    fn deref_mut(&mut self) -> &mut T {
        self.invalidate();
        &mut self.data
    }
}

impl<T, I> Indexed<T, I> {
    pub(super) fn invalidate(&mut self) {
        *self.index.get_mut() = None;
    }

    fn index(&self, valid: impl FnOnce(&I) -> bool, build: impl FnOnce() -> I) -> Arc<I> {
        let mut current = self.index.borrow_mut();
        if let Some(cached) = current.as_ref().filter(|i| valid(i)) {
            return cached.clone();
        }
        let next = Arc::new(build());
        *current = Some(next.clone());
        next
    }
}

#[derive(Debug)]
pub struct ProxyRows {
    lookup: ProxyIndex,
    groups: Vec<OnceLock<Vec<usize>>>,
    query: String,
    sort: ProxySortOrder,
    hide_timeout: bool,
}

impl ProxyRows {
    fn order<'a>(&'a self, catalog: &ProxyCatalog, group: usize) -> Option<&'a [usize]> {
        // 原始顺序直接引用成员表，其他排序在首次展开该组时计算。
        if self.query.is_empty() && !self.hide_timeout && self.sort == ProxySortOrder::Default {
            return None;
        }
        let data = catalog.groups.get(group)?;
        Some(self.groups.get(group)?.get_or_init(|| {
            self.lookup
                .order(catalog, data, &self.query, self.sort, self.hide_timeout)
        }))
    }

    pub(crate) fn len(&self, catalog: &ProxyCatalog, group: usize) -> usize {
        self.order(catalog, group).map_or_else(
            || catalog.groups.get(group).map_or(0, |g| g.members.len()),
            <[usize]>::len,
        )
    }

    fn source(&self, catalog: &ProxyCatalog, group: usize, position: usize) -> Option<usize> {
        self.order(catalog, group)
            .map_or(Some(position), |order| order.get(position).copied())
    }

    pub(crate) fn at(
        &self,
        catalog: &ProxyCatalog,
        group: usize,
        position: usize,
    ) -> Option<ProxyMemberView> {
        let original = self.source(catalog, group, position)?;
        self.lookup
            .row(catalog, catalog.groups.get(group)?, original)
    }
}

impl ProxiesState {
    pub(crate) fn rows(&self) -> Arc<ProxyRows> {
        self.catalog.index(
            |idx| {
                idx.query == self.search_query
                    && idx.sort == self.sort
                    && idx.hide_timeout == self.hide_timeout_proxies
            },
            || ProxyRows {
                lookup: ProxyIndex::new(&self.catalog),
                groups: (0..self.catalog.groups.len())
                    .map(|_| OnceLock::new())
                    .collect(),
                query: self.search_query.clone(),
                sort: self.sort,
                hide_timeout: self.hide_timeout_proxies,
            },
        )
    }

    pub(crate) fn count(&self, group: usize) -> usize {
        if self.search_query.is_empty() && !self.hide_timeout_proxies {
            return self
                .catalog
                .groups
                .get(group)
                .map_or(0, |g| g.members.len());
        }
        self.rows().len(&self.catalog, group)
    }

    pub(crate) fn member_name(&self, group: usize, position: usize) -> Option<&str> {
        let original = self.rows().source(&self.catalog, group, position)?;
        self.catalog
            .groups
            .get(group)?
            .members
            .get(original)
            .map(String::as_str)
    }

    pub(crate) fn position(&self, group: usize, name: &str) -> Option<usize> {
        let members = &self.catalog.groups.get(group)?.members;
        match self.rows().order(&self.catalog, group) {
            Some(order) => order.iter().position(|&i| members[i] == name),
            None => members.iter().position(|n| n == name),
        }
    }
}

#[derive(Debug)]
pub struct ConnectionRows {
    query: String,
    sort: ConnectionSortField,
    descending: bool,
    positions: Vec<usize>,
}

impl ConnectionsState {
    fn order(&self) -> Arc<ConnectionRows> {
        let closed = self.showing_closed();
        let snapshot = if closed { &self.closed } else { &self.snapshot };
        snapshot.index(
            |idx| {
                idx.query == self.search_query
                    && idx.sort == self.sort
                    && idx.descending == self.descending
            },
            || {
                let empty = Default::default();
                ConnectionRows {
                    query: self.search_query.clone(),
                    sort: self.sort,
                    descending: self.descending,
                    positions: snapshot.sorted_positions(
                        &self.search_query,
                        self.sort,
                        self.descending,
                        if closed { &empty } else { &self.rates },
                    ),
                }
            },
        )
    }

    pub fn matching_count(&self) -> usize {
        if self.search_query.is_empty() {
            return self.displayed_snapshot().connections.len();
        }
        self.order().positions.len()
    }

    pub(crate) fn rows(&self) -> impl ExactSizeIterator<Item = &ConnectionItem> + '_ {
        let index = self.order();
        let snapshot: &ConnectionSnapshot = self.displayed_snapshot();
        (0..index.positions.len()).map(move |i| &snapshot.connections[index.positions[i]])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cordtui_domain::{ProxyGroup, ProxyGroupType};

    #[test]
    fn proxy_order_is_lazy_shared_and_invalidated_on_edit() {
        let mut view = ProxiesState::default();
        for name in ["East", "West"] {
            view.catalog.groups.push(ProxyGroup {
                name: name.into(),
                group_type: ProxyGroupType::Selector,
                now: None,
                fixed: None,
                members: vec!["One".into(), "Two".into()],
            });
        }
        let plain = view.rows();
        assert_eq!(view.member_name(0, 1), Some("Two"));
        assert!(plain.groups.iter().all(|group| group.get().is_none()));
        view.search_query = "tw".into();
        let search = view.rows();
        assert!(!Arc::ptr_eq(&search, &plain));
        assert_eq!(view.member_name(0, 0), Some("Two"));
        assert_eq!(search.groups[0].get(), Some(&vec![1]));
        assert!(search.groups[1].get().is_none());
        let previous = view.clone();
        assert!(Arc::ptr_eq(&previous.rows(), &search));
        view.catalog.groups[0].members.clear();
        assert!(!Arc::ptr_eq(&view.rows(), &search));
        assert_eq!(view.member_name(0, 0), None);
        assert_eq!(previous.member_name(0, 0), Some("Two"));
    }

    #[test]
    fn history_and_live_have_independent_indices() {
        let mut view = ConnectionsState::new();
        view.snapshot.connections.push(ConnectionItem {
            id: "live".into(),
            ..Default::default()
        });
        view.closed.connections.push(ConnectionItem {
            id: "past".into(),
            ..Default::default()
        });
        let live = view.order();
        assert_eq!(view.rows().next().unwrap().id, "live");
        view.history_pinned = true;
        let history = view.order();
        assert!(!Arc::ptr_eq(&live, &history));
        assert_eq!(view.rows().next().unwrap().id, "past");
        view.history_pinned = false;
        assert!(Arc::ptr_eq(&view.order(), &live));
        view.descending = !view.descending;
        assert!(!Arc::ptr_eq(&view.order(), &live));
        view.snapshot.connections.clear();
        assert!(view.showing_closed());
        assert_eq!(view.rows().next().unwrap().id, "past");
    }
}
