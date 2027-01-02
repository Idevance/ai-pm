//! Goal-chat 上下文供给层 HTTP 读端口适配（DEV-TASK-187）。
//!
//! 依赖倒置（与 R7 端口同模式）：端口 [`CognitionReadPort`] 定义在
//! pm-application（`goal_chat::context_provider`），本模块以 pm-infrastructure
//! 的三个只读客户端（kb/pc/projc read client，TB-002 Service JWT）实现装配。
//! 任一服务缺部署配置时该服务的方法返回 `Unavailable(provider_not_configured)`
//! —— fail-closed，不回落示例数据、不伪造响应（DEV-决策-037 D5）。

use std::sync::Arc;

use pm_application::goal_chat::context_provider::{
    CognitionReadPort, ContextProviderConfig, ContextRuntime, ProviderError, ProviderErrorKind,
};
use pm_application::goal_chat::domain_object::ResolverRegistry;

use crate::kb_read_client::KbReadClient;
use crate::pc_read_client::PcReadClient;
use crate::projc_read_client::ProjCReadClient;

const NOT_CONFIGURED: &str = "provider_not_configured";

fn unconfigured() -> ProviderError {
    ProviderError {
        kind: ProviderErrorKind::Unavailable,
        code: NOT_CONFIGURED.to_string(),
    }
}

/// pm-infrastructure 只读客户端 → [`CognitionReadPort`] 装配。
pub struct HttpCognitionReadPort {
    kb: Option<Arc<KbReadClient>>,
    pc: Option<Arc<PcReadClient>>,
    projc: Option<Arc<ProjCReadClient>>,
}

impl HttpCognitionReadPort {
    pub fn from_env() -> Self {
        Self {
            kb: KbReadClient::from_env().map(Arc::new),
            pc: PcReadClient::from_env().map(Arc::new),
            projc: ProjCReadClient::from_env().map(Arc::new),
        }
    }

    pub fn is_configured(&self) -> (bool, bool, bool) {
        (self.kb.is_some(), self.pc.is_some(), self.projc.is_some())
    }
}

fn map_kb(e: crate::kb_read_client::KbReadError) -> ProviderError {
    use crate::kb_read_client::KbReadError as E;
    let (kind, code) = match e {
        E::BadRequest(c) => (ProviderErrorKind::BadRequest, c),
        E::NotFound(c) => (ProviderErrorKind::NotFound, c),
        E::Unauthorized(c) => (ProviderErrorKind::Unauthorized, c),
        E::Unavailable(_) => (ProviderErrorKind::Unavailable, "unavailable".to_string()),
    };
    ProviderError { kind, code }
}

fn map_pc(e: crate::pc_read_client::PcReadError) -> ProviderError {
    use crate::pc_read_client::PcReadError as E;
    let (kind, code) = match e {
        E::BadRequest(c) => (ProviderErrorKind::BadRequest, c),
        E::NotFound(c) => (ProviderErrorKind::NotFound, c),
        E::Unauthorized(c) => (ProviderErrorKind::Unauthorized, c),
        E::Unavailable(_) => (ProviderErrorKind::Unavailable, "unavailable".to_string()),
    };
    ProviderError { kind, code }
}

fn map_projc(e: crate::projc_read_client::ProjCReadError) -> ProviderError {
    use crate::projc_read_client::ProjCReadError as E;
    let (kind, code) = match e {
        E::BadRequest(c) => (ProviderErrorKind::BadRequest, c),
        E::NotFound(c) => (ProviderErrorKind::NotFound, c),
        E::Unauthorized(c) => (ProviderErrorKind::Unauthorized, c),
        E::Unavailable(_) => (ProviderErrorKind::Unavailable, "unavailable".to_string()),
    };
    ProviderError { kind, code }
}

#[async_trait::async_trait]
impl CognitionReadPort for HttpCognitionReadPort {
    async fn kb_list(&self, limit: Option<u32>) -> Result<serde_json::Value, ProviderError> {
        match &self.kb {
            Some(c) => c.list_documents(limit, None).await.map_err(map_kb),
            None => Err(unconfigured()),
        }
    }

    async fn kb_get(&self, document_id: &str) -> Result<serde_json::Value, ProviderError> {
        match &self.kb {
            Some(c) => c.get_document(document_id).await.map_err(map_kb),
            None => Err(unconfigured()),
        }
    }

    async fn pc_list(
        &self,
        product_id: &str,
        limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        match &self.pc {
            Some(c) => c
                .list_objects(product_id, limit, None)
                .await
                .map_err(map_pc),
            None => Err(unconfigured()),
        }
    }

    async fn pc_get(
        &self,
        product_id: &str,
        object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        match &self.pc {
            Some(c) => c.get_object(product_id, object_id).await.map_err(map_pc),
            None => Err(unconfigured()),
        }
    }

    async fn projc_list_projects(&self) -> Result<serde_json::Value, ProviderError> {
        match &self.projc {
            Some(c) => c.list_projects().await.map_err(map_projc),
            None => Err(unconfigured()),
        }
    }

    async fn projc_list(
        &self,
        project_id: &str,
        limit: Option<u32>,
    ) -> Result<serde_json::Value, ProviderError> {
        match &self.projc {
            Some(c) => c
                .list_objects(project_id, limit, None)
                .await
                .map_err(map_projc),
            None => Err(unconfigured()),
        }
    }

    async fn projc_get(
        &self,
        project_id: &str,
        object_id: &str,
    ) -> Result<serde_json::Value, ProviderError> {
        match &self.projc {
            Some(c) => c.get_object(project_id, object_id).await.map_err(map_projc),
            None => Err(unconfigured()),
        }
    }

    fn source_availability(&self) -> (bool, bool, bool) {
        self.is_configured()
    }
}

/// 生产装配：HTTP 读端口 + 接通 congition 的解析器注册表 + env 预算配置。
pub fn http_context_runtime() -> ContextRuntime {
    let port: Arc<dyn CognitionReadPort> = Arc::new(HttpCognitionReadPort::from_env());
    ContextRuntime::new(
        port.clone(),
        ResolverRegistry::with_port(port),
        ContextProviderConfig::from_env(),
    )
}

/// 仅端口（pm-api Domain Context 注册表等已有本地构造路径时复用）。
pub fn http_cognition_port() -> Arc<dyn CognitionReadPort> {
    Arc::new(HttpCognitionReadPort::from_env())
}
