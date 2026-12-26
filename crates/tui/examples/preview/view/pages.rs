use super::*;

impl Preview {
    pub(super) fn welcome(&self, c: &mut Canvas, r: Rect) {
        let b = inset(r, r.width.saturating_sub(64) / 2);
        let y = r.height.saturating_sub(11) / 2;
        c.label(
            b,
            y,
            self.t(("开始使用 cordtui", "Get started with cordtui")),
            c.p.accent,
        );
        c.label(
            b,
            y + 2,
            self.t((
                "尚无配置。导入第一条订阅后即可选择节点。",
                "Import a profile to choose a proxy node.",
            )),
            INK,
        );
        c.label(
            b,
            y + 4,
            self.t((
                "离线体验只使用示例地址，不访问网络。",
                "Offline preview uses sample sources only.",
            )),
            DIM,
        );
        c.link(
            col(row(b, y + 7, 1), 0, 25),
            Action::Import,
            self.t(("a  导入订阅", "a  Import profile")),
            true,
        );
        c.link(
            col(row(b, y + 7, 1), 26, 23),
            Action::Help,
            self.t(("?  快捷键", "?  Shortcuts")),
            false,
        );
    }

    pub(super) fn profile_modal(
        &self,
        c: &mut Canvas,
        b: Rect,
        name: &str,
        options: (bool, bool, bool),
    ) {
        let (local, rename, error) = options;
        c.label(
            b,
            1,
            if rename {
                self.t(("编辑配置名称", "Edit profile name"))
            } else {
                self.t(("导入订阅", "Import profile"))
            },
            INK,
        );
        c.right(b, 1, self.t(("离线样例", "Offline demo")), c.p.accent);
        if !rename {
            c.link(
                col(row(b, 3, 1), 0, 24),
                Action::Source(false),
                self.t(("订阅链接", "Subscription URL")),
                !local,
            );
            c.link(
                col(row(b, 3, 1), 25, 24),
                Action::Source(true),
                self.t(("本地 YAML", "Local YAML")),
                local,
            );
        }
        c.label(
            b,
            4,
            if local {
                "  sample.yaml"
            } else {
                "  https://example.com/sample.yaml"
            },
            DIM,
        );
        c.label(b, 6, self.t(("名称", "Name")), DIM);
        let input = col(row(b, 6, 1), 8, 31);
        c.fill(input, c.p.bg);
        let text = if name.is_empty() && !rename {
            format!(" Demo-{:02}", self.profiles.len() + 1)
        } else {
            format!(" {name}▏")
        };
        c.label(input, 0, &text, if name.is_empty() { DIM } else { INK });
        c.link(
            col(row(b, 6, 1), 40, 10),
            Action::Erase,
            self.t(("退格", "Delete")),
            false,
        );
        let hint = if error {
            if self.profiles.len() >= 32 && !rename {
                ("已达 32 条上限", "Limit of 32 profiles reached")
            } else {
                ("名称为空或已存在，请修改", "Enter a unique, non-empty name")
            }
        } else if rename {
            ("修改名称后按 Enter 保存", "Enter saves the name")
        } else {
            (
                "Tab 切换来源，直接输入名称或使用默认值",
                "Tab changes source. Type a name or keep default.",
            )
        };
        c.label(b, 8, self.t(hint), if error { BAD } else { DIM });
        c.label(
            b,
            9,
            self.t((
                "演示使用固定来源，请勿输入真实订阅。",
                "Fixed samples only. Do not enter private URLs.",
            )),
            DIM,
        );
    }
    pub(super) fn profiles_view(&self, c: &mut Canvas, r: Rect) {
        c.label(r, 0, self.t(("配置管理", "Profiles")), INK);
        c.link(
            col(row(r, 0, 1), r.width - 21, 21),
            Action::Import,
            self.t(("+ 导入订阅   a", "+ Import profile  a")),
            true,
        );
        let current = format!("{}   {}", self.t(("已启用", "Active")), self.current_name());
        c.label(r, 2, &current, GOOD);
        if let Some(notice) = self.notice {
            c.right(r, 2, self.t(notice), c.p.accent);
        }
        let list = row(r, 4, r.height);
        c.hits.scroll = list;
        let step = (list.height / 4).clamp(2, if self.skin == Skin::Aurora { 4 } else { 5 });
        let cap = (list.height / step) as usize;
        let start = (self.cursor() + 1).saturating_sub(cap);
        for (i, p) in self.profiles.iter().enumerate().skip(start).take(cap) {
            let block = row(list, (i - start) as u16 * step, step - u16::from(step >= 4));
            let y = u16::from(block.height >= 4);
            let active = Some(i) == self.current;
            if self.skin != Skin::Aurora {
                c.fill(block, c.p.panel);
            }
            c.selectable(block, Action::Use(i), i == self.cursor(), y);
            let b = inset(block, 2);
            c.label(b, y, &p.name, INK);
            c.label(
                col(b, 20, 10),
                y,
                if active {
                    self.t(("✓ 生效", "✓ Active"))
                } else if p.local {
                    "YAML"
                } else {
                    "HTTP"
                },
                if active { GOOD } else { DIM },
            );
            if b.width >= 76 {
                c.label(
                    col(b, 35, 21),
                    y,
                    if p.local {
                        "sample.yaml"
                    } else {
                        "example.com"
                    },
                    DIM,
                );
                if !p.local {
                    c.right(
                        col(b, 0, b.width - 21),
                        y,
                        &format!("{}%", p.used * 100 / p.quota),
                        if p.used * 4 >= p.quota * 3 { WARN } else { UP },
                    );
                }
            }
            let edit = col(row(b, y, 1), b.width - 19, 8);
            let update = col(row(b, y, 1), b.width - 10, 10);
            c.link(edit, Action::EditName(i), self.t(("编辑", "Edit")), false);
            c.link(
                update,
                Action::Refresh(i),
                if p.local {
                    self.t(("重载", "Reload"))
                } else {
                    self.t(("更新", "Update"))
                },
                false,
            );
            let usage = if p.local {
                self.t(("本地文件 · 无配额", "Local file · No quota"))
                    .into()
            } else {
                format!("{} / {} GiB", p.used, p.quota)
            };
            c.label(b, y + 1, &usage, DIM);
            if !p.local {
                let bar = col(b, 20, b.width - 38);
                let width = bar.width.min(64) as usize;
                let n = width * p.used as usize / p.quota as usize;
                c.label(bar, y + 1, &"─".repeat(width), rgb(0x505464));
                c.label(
                    bar,
                    y + 1,
                    &"━".repeat(n),
                    if self.skin == Skin::Ember {
                        c.p.accent
                    } else {
                        DOWN
                    },
                );
            }
            c.right(
                b,
                y + 1,
                if p.updated {
                    self.t(("刚刚更新", "Just updated"))
                } else {
                    self.t(("2 小时前", "2 hours ago"))
                },
                DIM,
            );
        }
    }
    pub(super) fn tools(&self, c: &mut Canvas, r: Rect) {
        c.label(r, 0, self.t(("工具", "Tools")), INK);
        c.right(
            r,
            0,
            self.t(("选择项目查看详情", "Choose an item for details")),
            DIM,
        );
        let body = row(r, 2, r.height);
        let (list, info) = if body.width >= 86 {
            split(body, body.width - 37, 3)
        } else {
            (body, Rect::default())
        };
        let count = list.height as usize;
        let start = (self.cursor() + 1).saturating_sub(count);
        c.hits.scroll = list;
        let mut y = 0;
        for (i, label) in TOOLS.iter().enumerate().skip(start).take(count) {
            let group = TOOL_GROUPS.iter().rev().find(|(n, _)| *n <= i);
            if let Some(&(first, title)) = group {
                if i == first || i == start {
                    if count >= 19 && i > start && y < count as u16 - (TOOLS.len() - i) as u16 {
                        y += 1;
                    }
                    c.label(list, y, self.t(title), c.p.accent);
                }
            }
            let item = col(row(list, y, 1), 16, list.width);
            c.selectable(item, Action::Tool(i), self.cursor() == i, 0);
            c.label(
                inset(item, 2),
                0,
                self.t(*label),
                if i == self.cursor() { INK } else { DIM },
            );
            c.right(
                item,
                0,
                if i == 0 {
                    self.t(("9 项  ›", "9 fields  ›"))
                } else {
                    "›"
                },
                DIM,
            );
            y += 1;
        }
        if !info.is_empty() {
            let info = row(info, 0, info.height.min(10));
            c.fill(info, c.p.panel);
            let b = inset(info, 2);
            c.label(b, 1, self.t(TOOLS[self.cursor()]), INK);
            c.label(b, 3, self.tool_hint(), DIM);
            c.link(
                row(b, 6, 1),
                self.focused_action(),
                self.t(("Enter 打开", "Enter Open")),
                true,
            );
        }
    }
    fn tool_hint(&self) -> &'static str {
        self.t([
            ("端口、局域网与连接选项", "Ports, LAN and connections"),
            ("切换中文与英文", "Toggle Chinese and English"),
            ("切换下一套设计", "Cycle designs"),
            ("查看预览快捷键", "Preview shortcuts"),
            ("自动更新、导出与恢复", "Auto-update and restore"),
            ("系统代理与虚拟网卡", "System proxy and TUN"),
            ("域名查询与缓存", "Lookups and cache"),
            ("查看内核运行记录", "Core activity"),
            ("虚拟组网与对端", "Mesh peers"),
            ("代理集、规则集与 Geo", "Providers, rules and Geo"),
            ("路由与网卡选项", "Routes and interfaces"),
            ("域名探测与端口", "Domain and port detection"),
            ("时间同步与间隔", "Time synchronization"),
            ("HTTPS 抓包选项", "HTTPS capture options"),
            ("根证书状态", "Root certificate status"),
            ("重写模块列表", "Rewrite modules"),
            ("主机名列表", "Host list"),
            ("缓存与过滤", "Cache and filters"),
            ("版本与项目信息", "Version and project details"),
        ][self.cursor()])
    }
    pub(super) fn detail(&self, c: &mut Canvas, r: Rect) {
        let i = self.cursor();
        if self.page == Page::Tools {
            c.label(r, 1, self.t(TOOLS[i]), c.p.accent);
            c.label(r, 4, self.tool_hint(), INK);
            c.label(
                r,
                7,
                self.t((
                    "本轮仅预览此入口，未连接内核。",
                    "Menu preview only. No engine connected.",
                )),
                DIM,
            );
        } else {
            c.label(r, 1, HOSTS[i], c.p.accent);
            if self.page == Page::Requests {
                c.label(r, 3, "TCP    ·    443    ·    HTTPS", INK);
                c.label(
                    r,
                    5,
                    &format!("PROXY   →   {}", self.nodes[self.active].name),
                    GOOD,
                );
                c.label(r, 7, &format!("{} ms", 18 + i * 13), DIM);
            } else {
                c.label(r, 3, self.period_title(), INK);
                c.label(r, 5, &format!("↓  {} MiB", self.volume(i)), DOWN);
                c.label(r, 7, &format!("↑  {} MiB", self.volume(i) / 8), UP);
            }
        }
    }
    fn period_title(&self) -> &'static str {
        self.t([
            ("今日", "Today"),
            ("本周", "This week"),
            ("本月", "This month"),
        ][self.period])
    }
    fn volume(&self, i: usize) -> usize {
        [1340, 810, 675, 483, 295, 120, 65, 42][i] * [1, 5, 21][self.period]
    }
    pub(super) fn activity(&self, c: &mut Canvas, r: Rect) {
        let stats = self.page == Page::Traffic;
        let title = if stats {
            self.t(("流量统计   /   域名排行", "Traffic   /   Top domains"))
        } else {
            self.t(("请求分析   /   活跃连接", "Requests   /   Connections"))
        };
        c.label(r, 0, title, INK);
        let button = col(row(r, 0, 1), r.width - 22, 22);
        c.link(
            button,
            Action::Period,
            if stats {
                self.period_title()
            } else if self.paused {
                self.t(("已暂停 · 继续", "Paused · Resume"))
            } else {
                self.t(("暂停", "Pause"))
            },
            true,
        );
        let sum: usize = (0..HOSTS.len()).map(|i| self.volume(i)).sum();
        if stats {
            c.label(r, 2, &format!("↓  {} MiB", sum), DOWN);
            c.label(
                col(r, 22, 24),
                2,
                &format!(
                    "↑  {} MiB",
                    (0..HOSTS.len()).map(|i| self.volume(i) / 8).sum::<usize>()
                ),
                UP,
            );
        } else {
            c.label(
                r,
                2,
                &format!("8 TCP    ·    PROXY  →  {}", self.nodes[self.active].name),
                c.p.accent,
            );
        }
        let body = row(r, 4, r.height);
        let step = (body.height / 8).clamp(1, 2);
        c.hits.scroll = body;
        for (i, host) in HOSTS.iter().enumerate() {
            let line = row(body, i as u16 * step, 1);
            c.selectable(line, Action::Use(i), i == self.cursor(), 0);
            let b = inset(line, 2);
            c.label(b, 0, host, INK);
            if stats {
                let bar = col(b, 22, b.width - 36);
                let n = (bar.width as usize * self.volume(i)).div_ceil(self.volume(0));
                c.label(bar, 0, &"━".repeat(n), DOWN);
                c.right(b, 0, &format!("{} MiB", self.volume(i)), DIM);
            } else {
                c.label(col(b, 22, 18), 0, "HTTPS · 443", DIM);
                if b.width >= 68 {
                    c.label(col(b, 44, 16), 0, "TCP", UP);
                }
                c.right(b, 0, &format!("{} ms  ›", 18 + 13 * i), GOOD);
            }
        }
    }
}

impl Preview {
    pub(super) fn general(&self, c: &mut Canvas, r: Rect) {
        let i = self.cursor();
        let field = &FIELDS[i];
        let pending = self
            .draft
            .iter()
            .zip(self.saved)
            .filter(|(a, b)| **a != *b)
            .count();
        let button = col(row(r, 0, 1), 0, 12);
        c.hit(button, Action::Go(Page::Tools));
        c.label(button, 0, self.t(("‹ 工具", "‹ Tools")), c.p.accent);
        c.label(
            col(r, 12, r.width - 32),
            0,
            self.t(("常规设置", "General settings")),
            INK,
        );
        let state = if pending == 0 {
            self.t(("✓ 已应用", "✓ Applied")).into()
        } else {
            format!("{pending} {}", self.t(("待应用", "pending")))
        };
        c.right(r, 0, &state, if pending == 0 { GOOD } else { WARN });
        let body = row(r, 2, r.height);
        let side = self.skin == Skin::Aurora && r.width >= 95 && r.height >= 19;
        let (list, detail) = if side {
            let (list, d) = split(body, body.width - 38, 3);
            (list, row(d, 0, 16))
        } else {
            let h = if body.height >= 13 { 3 } else { 2 };
            (row(body, 0, body.height - h), row(body, body.height - h, h))
        };
        let list = if list.height >= 22 {
            c.label(list, 0, self.t(("分类", "Group")), DIM);
            c.label(col(list, 17, 15), 0, self.t(("选项", "Option")), DIM);
            if list.width >= 95 {
                c.label(
                    col(list, 41, 18),
                    0,
                    if self.skin == Skin::Ember {
                        self.t(("用途", "Description"))
                    } else {
                        self.t(("配置键", "Config key"))
                    },
                    DIM,
                );
            }
            c.right(
                col(list, 0, list.width - 12),
                0,
                self.t(("来源", "Source")),
                DIM,
            );
            c.right(inset(list, 2), 0, self.t(("当前值", "Value")), DIM);
            row(list, 2, list.height)
        } else {
            list
        };
        c.hits.scroll = list;
        let step = if list.height >= 18 { 2 } else { 1 };
        let gap = if list.height >= step * 9 + 3 { 1 } else { 0 };
        let fold = self.skin == Skin::Ember;
        let capacity = (list.height / step) as usize;
        let start = (i + 1).saturating_sub(capacity);
        let mut y = 0;
        for (n, f) in FIELDS.iter().enumerate().skip(start).take(capacity) {
            let g = n / 3;
            let collapsed = self.collapsed && g == i / 3;
            if n % 3 == 0 || n == start {
                if n != start {
                    y += gap;
                }
                let header = col(row(list, y, 1), 0, 15);
                c.hit(
                    header,
                    if fold {
                        Action::Fold(g)
                    } else {
                        Action::Group(g)
                    },
                );
                let icon = if !fold {
                    ""
                } else if collapsed {
                    "+ "
                } else {
                    "− "
                };
                c.label(
                    header,
                    0,
                    &format!("{icon}{}", self.t(GROUPS[g])),
                    c.p.accent,
                );
                if collapsed {
                    c.label(
                        col(list, 16, 32),
                        y,
                        self.t(("▸ Enter 展开", "▸ Enter to expand")),
                        INK,
                    );
                    y += step;
                }
            }
            if collapsed {
                continue;
            }
            let line = col(row(list, y, 1), 15, list.width);
            c.selectable(line, Action::Edit(n), n == i, 0);
            let b = inset(line, 2);
            c.label(b, 0, self.t(f.label), if n == i { c.p.accent } else { INK });
            let (origin, color) = if self.draft[n] != self.saved[n] {
                (self.t(("待应用", "Pending")), WARN)
            } else if self.draft[n].is_none() {
                (self.t(("继承", "Inherited")), DIM)
            } else {
                (self.t(("覆写", "Override")), UP)
            };
            if b.width >= 76 {
                c.label(
                    col(b, 24, 31),
                    0,
                    if fold { self.t(f.hint) } else { f.key },
                    DIM,
                );
            }
            c.right(col(b, 0, b.width - 10), 0, origin, color);
            c.right(b, 0, &format!("{}  ›", self.value(n, self.draft[n])), INK);
            y += step;
        }
        c.fill(detail, c.p.panel);
        let b = inset(detail, 2);
        let active = format!(
            "{}  {}",
            self.t(("生效", "Active")),
            self.value(i, self.saved[i])
        );
        let default = format!("{}  {}", self.t(("订阅", "Profile")), self.value(i, None));
        if side {
            c.label(b, 1, self.t(field.label), INK);
            c.label(b, 3, field.key, c.p.accent);
            c.label(b, 5, self.t(field.hint), DIM);
            c.label(b, 8, &default, DIM);
            c.label(b, 10, &active, GOOD);
            c.link(
                row(b, 13, 1),
                self.focused_action(),
                self.t(("Enter 编辑", "Enter Edit")),
                true,
            );
        } else {
            c.label(b, 0, field.key, c.p.accent);
            c.label(b, 1, self.t(field.hint), DIM);
            c.right(b, 0, &active, GOOD);
            c.right(b, 1, &default, DIM);
        }
    }
    pub(super) fn proxies(&self, c: &mut Canvas, r: Rect) -> usize {
        let i = self.cursor();
        let active = &self.nodes[self.active];
        c.hit(row(r, 0, 1), Action::Locate);
        c.label(
            r,
            0,
            &format!(
                "{}   PROXY  →  {}",
                self.t(("当前出口", "Active exit")),
                active.name
            ),
            INK,
        );
        c.right(
            r,
            0,
            &format!(
                "{}   ·   {}",
                self.latency(self.active).0,
                self.t(("12 个节点", "12 nodes"))
            ),
            c.p.accent,
        );
        let mut list = row(r, 2, r.height);
        let aurora = self.skin == Skin::Aurora;
        let ember = self.skin == Skin::Ember;
        if aurora {
            c.label(list, 0, self.t(("节点", "Node")), DIM);
            c.label(
                col(list, 19, 30),
                0,
                self.t(("往返延迟   0 – 200 ms", "Round trip   0 – 200 ms")),
                DIM,
            );
            list = row(list, 1, list.height);
            if list.width >= 90 && list.height >= 18 {
                let (l, b) = split(list, list.width - 34, 3);
                list = l;
                let b = row(b, 0, 17);
                c.fill(b, c.p.panel);
                let b = inset(b, 2);
                c.label(b, 1, self.t(("所选节点", "Selected node")), c.p.accent);
                c.label(b, 3, &self.nodes[i].name, INK);
                let (delay, color) = self.latency(i);
                c.right(b, 3, &delay, color);
                c.label(b, 5, &self.nodes[i].kind, DIM);
                c.right(b, 5, "UDP", DIM);
                c.label(b, 8, self.t(("相对当前出口", "Compared with active")), DIM);
                let diff = match (self.nodes[i].delay, active.delay) {
                    (Delay::Ms(n), Delay::Ms(m)) => format!("{:+} ms", n as i64 - m as i64),
                    _ => "—".into(),
                };
                c.label(b, 10, &diff, INK);
                c.link(
                    row(b, 13, 1),
                    Action::Use(i),
                    self.t(("Enter 使用节点", "Enter Use node")),
                    true,
                );
                c.link(
                    row(b, 15, 1),
                    Action::Test(i),
                    self.t(("t 重新测速", "t Retest")),
                    false,
                );
            }
        }
        c.hits.scroll = list;
        if ember {
            let cols = if list.width >= 108 { 4 } else { 2 };
            let per = (4 / cols) as u16;
            let group_h = (list.height / 3).min(8);
            let step = ((group_h - 1) / per).clamp(1, 5);
            let mut y = 0;
            for (g, label) in [
                ("亚太", "Asia Pacific"),
                ("欧洲", "Europe"),
                ("美洲", "Americas"),
            ]
            .into_iter()
            .enumerate()
            {
                let collapsed = self.collapsed && i / 4 == g;
                let header = row(list, y, 1);
                c.hit(header, Action::Fold(g));
                let tag = if collapsed { "▸ +" } else { "−" };
                c.label(
                    header,
                    0,
                    &format!("{tag}  {}   4", self.t(label)),
                    if i / 4 == g { c.p.accent } else { DIM },
                );
                y += 1;
                if collapsed {
                    continue;
                }
                for j in 0..4 {
                    let w = (list.width + 2) / cols as u16;
                    let tile = col(
                        row(
                            list,
                            y + (j / cols) as u16 * step,
                            step - u16::from(step >= 3),
                        ),
                        (j % cols) as u16 * w,
                        w - 2,
                    );
                    self.node(c, tile, g * 4 + j);
                }
                y += step * per;
                if group_h > 1 + step * per {
                    y += 1;
                }
            }
            return cols;
        }
        let cols = if aurora || list.width < 60 {
            1
        } else if list.width >= 124 {
            4
        } else if list.width >= 90 {
            3
        } else {
            2
        };
        let rows = self.nodes.len().div_ceil(cols);
        let step = (list.height / rows as u16).clamp(1, if aurora { 2 } else { 5 });
        let n = list.height as usize / step as usize * cols;
        let start = (i / cols * cols + cols).saturating_sub(n);
        for j in 0..n.min(self.nodes.len() - start) {
            let w = (list.width + 2) / cols as u16;
            let cell = col(
                row(list, (j / cols) as u16 * step, step - u16::from(step >= 3)),
                (j % cols) as u16 * w,
                w - 2,
            );
            self.node(c, cell, start + j);
        }
        cols
    }
    fn node(&self, c: &mut Canvas, r: Rect, i: usize) {
        let aurora = self.skin == Skin::Aurora;
        let node = &self.nodes[i];
        let focus = self.cursor() == i;
        let y = u16::from(r.height >= 4);
        if !aurora && r.height > 1 {
            c.fill(r, c.p.panel);
        }
        c.selectable(r, Action::Use(i), focus, y);
        let b = inset(r, if r.width < 28 { 1 } else { 2 });
        c.label(b, y, &node.name, if focus { c.p.accent } else { INK });
        if i == self.active {
            c.label(col(b, 7, 9), y, self.t(("✓ 生效", "✓ Active")), GOOD);
        }
        let (delay, color) = self.latency(i);
        let target = col(row(b, y, 1), b.width - 8, 8);
        c.hit(target, Action::Test(i));
        c.right(target, 0, &delay, color);
        if aurora {
            let track = col(b, 17, b.width - 28);
            c.label(track, y, &"─".repeat(track.width.into()), rgb(0x405669));
            if let Delay::Ms(ms) = node.delay {
                let len = (ms * track.width as u32)
                    .div_ceil(200)
                    .min(track.width.into());
                c.label(
                    track,
                    y,
                    &"━".repeat(len as usize),
                    if ms < 100 { UP } else { DOWN },
                );
            }
        } else if r.height >= 2 {
            c.label(b, y + 1, &node.kind, DIM);
            c.right(b, y + 1, "UDP", DIM);
        } else if b.width >= 38 {
            c.label(col(b, 17, 12), y, &node.kind, DIM);
        }
    }
}
