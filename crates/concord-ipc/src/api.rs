use crate::client::{IpcClient, IpcStream};
use crate::error::IpcError;
use crate::types::{
    Capabilities, ChangeSeq, ConfigApplyParams, ConfigApplyResult, ConfigPatchParams,
    ConfigValidateParams, ConfigValidateResult, ConnectionCloseParams, ConnectionDelta,
    ConnectionSnapshot, ConnectionWatchParams, CoreEvent, CoreInitParams, CoreStats,
    CoreStatsParams, DelayResult, DelayRunEvent, DelayRunParams, DelayTestParams, DnsEntry,
    DnsQueryParams, DnsQueryResult, DnsWatchParams, Empty, EngineStartParams, EngineStateParams,
    EngineStatus, EventsWatchParams, GeneralState, GeoUpdateParams, HelloParams, HelloResult,
    LogEntry, LogWatchParams, MeshExitNodeParams, MeshParams, MeshPingParams, MeshPingResult,
    MeshStatus, MeshWatchParams, MitmBodyParams, MitmBodyResult, MitmCertificate,
    MitmExchangeParams, MitmExchangeResult, MitmExchangesParams, MitmExchangesResult,
    MitmFetchModuleParams, MitmModuleStatusList, MitmQueryAnswer, MitmQueryParams,
    MitmScriptParams, MitmScriptResult, MitmValidateParams, MitmValidateResult, OutboundIp,
    OutboundIpParams, ProviderList, ProviderNameParams, ProxyDelta, ProxyGroups, ProxySelectParams,
    ProxySelectResult, ProxyStates, ProxyStatesParams, ProxyWatchParams, RuleList,
    RuleSetDumpParams, ServiceList, ServicesParams, TextResult, Traffic, TrafficWatchParams,
    TunStartParams, WarningList,
};

/// 供契约测试自动核对的方法元数据描述。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MethodDescriptor {
    pub name: &'static str,
    pub kind: &'static str,
    pub policy: Option<&'static str>,
}

/// 本 crate 已封装并导出的全部 Concord IPC 方法清单（与上游 `schema/api.json` 对齐）。
pub const SUPPORTED_METHODS: &[MethodDescriptor] = &[
    // 生命周期
    MethodDescriptor {
        name: "core.hello",
        kind: "rpc",
        policy: None,
    },
    MethodDescriptor {
        name: "core.init",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "core.stats",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "core.capabilities",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "core.lastWarnings",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "core.releaseMemory",
        kind: "unary",
        policy: None,
    },
    // 配置
    MethodDescriptor {
        name: "config.apply",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "config.patch",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "config.general",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "config.validate",
        kind: "unary",
        policy: None,
    },
    // 引擎 / TUN
    MethodDescriptor {
        name: "engine.state",
        kind: "stream",
        policy: Some("latest"),
    },
    MethodDescriptor {
        name: "engine.start",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "engine.stop",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "tun.start",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "tun.stop",
        kind: "unary",
        policy: None,
    },
    // 代理 / 测速
    MethodDescriptor {
        name: "proxy.groups",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "proxy.watch",
        kind: "stream",
        policy: Some("latest"),
    },
    MethodDescriptor {
        name: "proxy.select",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "proxy.states",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "delay.test",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "delay.run",
        kind: "stream",
        policy: Some("resync"),
    },
    // 资源 / 规则 / Geo
    MethodDescriptor {
        name: "provider.list",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "provider.update",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "provider.healthCheck",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "rule.list",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "convert.encodeLinks",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "convert.decodeLinks",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "ruleSet.dump",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "geo.update",
        kind: "unary",
        policy: None,
    },
    // 流量 / 连接 / DNS / 日志 / 全局事件
    MethodDescriptor {
        name: "traffic.watch",
        kind: "stream",
        policy: Some("latest"),
    },
    MethodDescriptor {
        name: "connection.watch",
        kind: "stream",
        policy: Some("resync"),
    },
    MethodDescriptor {
        name: "connection.close",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "dns.clearCache",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "dns.flushFakeIp",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "dns.query",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "dns.watch",
        kind: "stream",
        policy: Some("drop_oldest"),
    },
    MethodDescriptor {
        name: "log.watch",
        kind: "stream",
        policy: Some("drop_oldest"),
    },
    MethodDescriptor {
        name: "events.watch",
        kind: "stream",
        policy: Some("resync"),
    },
    // Mesh / 探针 / MITM
    MethodDescriptor {
        name: "mesh.status",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mesh.watch",
        kind: "stream",
        policy: Some("latest"),
    },
    MethodDescriptor {
        name: "mesh.setExitNode",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mesh.login",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mesh.logout",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mesh.ping",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "probe.outboundIp",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "probe.services",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.certificate",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.generateCertificate",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.exchanges",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.query",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.exchange",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.body",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.validate",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.moduleStatus",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.fetchModule",
        kind: "unary",
        policy: None,
    },
    MethodDescriptor {
        name: "mitm.runScript",
        kind: "unary",
        policy: None,
    },
];

impl IpcClient {
    // ------------------------------------------------------------------------
    // 生命周期（core.*）
    // ------------------------------------------------------------------------

    pub async fn core_hello(&self, params: &HelloParams) -> Result<HelloResult, IpcError> {
        self.call("core.hello", params).await
    }

    pub async fn core_init(&self, params: &CoreInitParams) -> Result<(), IpcError> {
        let _: Empty = self.call("core.init", params).await?;
        Ok(())
    }

    pub async fn core_stats(&self, params: &CoreStatsParams) -> Result<CoreStats, IpcError> {
        self.call("core.stats", params).await
    }

    pub async fn core_capabilities(&self) -> Result<Capabilities, IpcError> {
        self.call("core.capabilities", &Empty {}).await
    }

    pub async fn core_last_warnings(&self) -> Result<WarningList, IpcError> {
        self.call("core.lastWarnings", &Empty {}).await
    }

    pub async fn core_release_memory(&self) -> Result<(), IpcError> {
        let _: Empty = self.call("core.releaseMemory", &Empty {}).await?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // 配置（config.*）
    // ------------------------------------------------------------------------

    pub async fn config_apply(
        &self,
        params: &ConfigApplyParams,
    ) -> Result<ConfigApplyResult, IpcError> {
        self.call("config.apply", params).await
    }

    pub async fn config_patch(&self, params: &ConfigPatchParams) -> Result<ChangeSeq, IpcError> {
        self.call("config.patch", params).await
    }

    pub async fn config_general(&self) -> Result<GeneralState, IpcError> {
        self.call("config.general", &Empty {}).await
    }

    pub async fn config_validate(
        &self,
        params: &ConfigValidateParams,
    ) -> Result<ConfigValidateResult, IpcError> {
        self.call("config.validate", params).await
    }

    // ------------------------------------------------------------------------
    // 引擎 / TUN（engine.* / tun.*）
    // ------------------------------------------------------------------------

    pub async fn engine_state(
        &self,
        params: &EngineStateParams,
    ) -> Result<IpcStream<EngineStatus>, IpcError> {
        self.subscribe("engine.state", params, params.watch.credit)
            .await
    }

    /// 启动引擎，默认发送 `{}` 以同时兼容 `v0.1.1+3` 与上游 `main`。
    pub async fn engine_start(&self) -> Result<(), IpcError> {
        self.engine_start_with(&EngineStartParams::default()).await
    }

    pub async fn engine_start_with(&self, params: &EngineStartParams) -> Result<(), IpcError> {
        let _: Empty = self.call("engine.start", params).await?;
        Ok(())
    }

    pub async fn engine_stop(&self) -> Result<(), IpcError> {
        let _: Empty = self.call("engine.stop", &Empty {}).await?;
        Ok(())
    }

    pub async fn tun_start(&self, params: &TunStartParams) -> Result<(), IpcError> {
        let _: Empty = self.call("tun.start", params).await?;
        Ok(())
    }

    pub async fn tun_stop(&self) -> Result<(), IpcError> {
        let _: Empty = self.call("tun.stop", &Empty {}).await?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // 代理 / 测速（proxy.* / delay.*）
    // ------------------------------------------------------------------------

    pub async fn proxy_groups(&self) -> Result<ProxyGroups, IpcError> {
        self.call("proxy.groups", &Empty {}).await
    }

    pub async fn proxy_watch(
        &self,
        params: &ProxyWatchParams,
    ) -> Result<IpcStream<ProxyDelta, ProxyGroups>, IpcError> {
        self.subscribe("proxy.watch", params, params.watch.credit)
            .await
    }

    pub async fn proxy_select(
        &self,
        params: &ProxySelectParams,
    ) -> Result<ProxySelectResult, IpcError> {
        self.call("proxy.select", params).await
    }

    pub async fn proxy_states(&self, params: &ProxyStatesParams) -> Result<ProxyStates, IpcError> {
        self.call("proxy.states", params).await
    }

    pub async fn delay_test(&self, params: &DelayTestParams) -> Result<DelayResult, IpcError> {
        self.call("delay.test", params).await
    }

    pub async fn delay_run(
        &self,
        params: &DelayRunParams,
    ) -> Result<IpcStream<DelayRunEvent, Empty>, IpcError> {
        self.subscribe("delay.run", params, params.watch.credit)
            .await
    }

    // ------------------------------------------------------------------------
    // Provider / 规则 / Geo
    // ------------------------------------------------------------------------

    pub async fn provider_list(&self) -> Result<ProviderList, IpcError> {
        self.call("provider.list", &Empty {}).await
    }

    pub async fn provider_update(&self, name: impl Into<String>) -> Result<(), IpcError> {
        let _: Empty = self
            .call("provider.update", &ProviderNameParams { name: name.into() })
            .await?;
        Ok(())
    }

    pub async fn provider_health_check(&self, name: impl Into<String>) -> Result<(), IpcError> {
        let _: Empty = self
            .call(
                "provider.healthCheck",
                &ProviderNameParams { name: name.into() },
            )
            .await?;
        Ok(())
    }

    pub async fn rule_list(&self) -> Result<RuleList, IpcError> {
        self.call("rule.list", &Empty {}).await
    }

    pub async fn encode_links(
        &self,
        params: &crate::types::EncodeLinksParams,
    ) -> Result<crate::types::LinkList, IpcError> {
        self.call("convert.encodeLinks", params).await
    }
    pub async fn decode_links(
        &self,
        params: &crate::types::DecodeLinksParams,
    ) -> Result<crate::types::DecodedLinks, IpcError> {
        self.call("convert.decodeLinks", params).await
    }
    pub async fn rule_set_dump(&self, params: &RuleSetDumpParams) -> Result<TextResult, IpcError> {
        self.call("ruleSet.dump", params).await
    }

    pub async fn geo_update(&self, geo_type: impl Into<String>) -> Result<(), IpcError> {
        let _: Empty = self
            .call(
                "geo.update",
                &GeoUpdateParams {
                    geo_type: geo_type.into(),
                },
            )
            .await?;
        Ok(())
    }

    // ------------------------------------------------------------------------
    // 流量 / 连接 / DNS / 日志 / 全局事件
    // ------------------------------------------------------------------------

    pub async fn traffic_watch(
        &self,
        params: &TrafficWatchParams,
    ) -> Result<IpcStream<Traffic>, IpcError> {
        self.subscribe("traffic.watch", params, params.watch.credit)
            .await
    }

    pub async fn connection_watch(
        &self,
        params: &ConnectionWatchParams,
    ) -> Result<IpcStream<ConnectionDelta, ConnectionSnapshot>, IpcError> {
        self.subscribe("connection.watch", params, params.watch.credit)
            .await
    }

    pub async fn connection_close(&self, params: &ConnectionCloseParams) -> Result<(), IpcError> {
        let _: Empty = self.call("connection.close", params).await?;
        Ok(())
    }

    pub async fn dns_clear_cache(&self) -> Result<(), IpcError> {
        let _: Empty = self.call("dns.clearCache", &Empty {}).await?;
        Ok(())
    }

    pub async fn dns_flush_fake_ip(&self) -> Result<(), IpcError> {
        let _: Empty = self.call("dns.flushFakeIp", &Empty {}).await?;
        Ok(())
    }

    pub async fn dns_query(&self, params: &DnsQueryParams) -> Result<DnsQueryResult, IpcError> {
        self.call("dns.query", params).await
    }

    pub async fn dns_watch(
        &self,
        params: &DnsWatchParams,
    ) -> Result<IpcStream<DnsEntry, Empty>, IpcError> {
        self.subscribe("dns.watch", params, params.watch.credit)
            .await
    }

    pub async fn log_watch(
        &self,
        params: &LogWatchParams,
    ) -> Result<IpcStream<LogEntry, Empty>, IpcError> {
        self.subscribe("log.watch", params, params.watch.credit)
            .await
    }

    pub async fn events_watch(
        &self,
        params: &EventsWatchParams,
    ) -> Result<IpcStream<CoreEvent, Empty>, IpcError> {
        self.subscribe("events.watch", params, params.watch.credit)
            .await
    }

    // ------------------------------------------------------------------------
    // Mesh / 探针 / MITM
    // ------------------------------------------------------------------------

    pub async fn mesh_status(&self, params: &MeshParams) -> Result<MeshStatus, IpcError> {
        self.call("mesh.status", params).await
    }

    pub async fn mesh_watch(
        &self,
        params: &MeshWatchParams,
    ) -> Result<IpcStream<MeshStatus>, IpcError> {
        self.subscribe("mesh.watch", params, params.watch.credit)
            .await
    }

    pub async fn mesh_set_exit_node(&self, params: &MeshExitNodeParams) -> Result<(), IpcError> {
        let _: Empty = self.call("mesh.setExitNode", params).await?;
        Ok(())
    }

    pub async fn mesh_login(&self, params: &MeshParams) -> Result<(), IpcError> {
        let _: Empty = self.call("mesh.login", params).await?;
        Ok(())
    }

    pub async fn mesh_logout(&self, params: &MeshParams) -> Result<(), IpcError> {
        let _: Empty = self.call("mesh.logout", params).await?;
        Ok(())
    }

    pub async fn mesh_ping(&self, params: &MeshPingParams) -> Result<MeshPingResult, IpcError> {
        self.call("mesh.ping", params).await
    }

    pub async fn probe_outbound_ip(
        &self,
        params: &OutboundIpParams,
    ) -> Result<OutboundIp, IpcError> {
        self.call("probe.outboundIp", params).await
    }

    pub async fn probe_services(&self, params: &ServicesParams) -> Result<ServiceList, IpcError> {
        self.call("probe.services", params).await
    }

    pub async fn mitm_certificate(&self) -> Result<MitmCertificate, IpcError> {
        self.call("mitm.certificate", &Empty {}).await
    }

    pub async fn mitm_generate_certificate(&self) -> Result<MitmCertificate, IpcError> {
        self.call("mitm.generateCertificate", &Empty {}).await
    }

    pub async fn mitm_exchanges(
        &self,
        params: &MitmExchangesParams,
    ) -> Result<MitmExchangesResult, IpcError> {
        self.call("mitm.exchanges", params).await
    }

    pub async fn mitm_query(&self, params: &MitmQueryParams) -> Result<MitmQueryAnswer, IpcError> {
        self.call("mitm.query", params).await
    }

    pub async fn mitm_exchange(
        &self,
        params: &MitmExchangeParams,
    ) -> Result<MitmExchangeResult, IpcError> {
        self.call("mitm.exchange", params).await
    }

    pub async fn mitm_body(&self, params: &MitmBodyParams) -> Result<MitmBodyResult, IpcError> {
        self.call("mitm.body", params).await
    }

    pub async fn mitm_validate(
        &self,
        params: &MitmValidateParams,
    ) -> Result<MitmValidateResult, IpcError> {
        self.call("mitm.validate", params).await
    }

    pub async fn mitm_module_status(&self) -> Result<MitmModuleStatusList, IpcError> {
        self.call("mitm.moduleStatus", &Empty {}).await
    }

    pub async fn mitm_fetch_module(&self, params: &MitmFetchModuleParams) -> Result<(), IpcError> {
        let _: Empty = self.call("mitm.fetchModule", params).await?;
        Ok(())
    }

    pub async fn mitm_run_script(
        &self,
        params: &MitmScriptParams,
    ) -> Result<MitmScriptResult, IpcError> {
        self.call("mitm.runScript", params).await
    }
}
