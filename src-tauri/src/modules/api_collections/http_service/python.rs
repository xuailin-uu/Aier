use super::*;
use crate::modules::api_collections::python::{
    environment::{Owner, PythonEnvironmentService},
    *,
};

impl CollectionHttpService {
    fn python(&self) -> AppResult<&PythonEnvironmentService> {
        self.inner
            .python
            .as_ref()
            .ok_or_else(|| error("python_unavailable", "Python 环境服务不可用"))
    }
    async fn python_owner(&self, owner: &str, node: &str) -> AppResult<Owner> {
        validate_id(owner)?;
        validate_id(node)?;
        if self.inner.closed.is_cancelled() {
            return Err(error("closing", "接口工作区正在关闭"));
        }
        let reservation = self
            .inner
            .structure
            .clone()
            .try_read_owned()
            .map_err(|_| error("busy", "目录正在变更，请稍后重试"))?;
        let definition = self.inner.repository.get(node).await?;
        let subscriber = self.inner.subscriber.lock().await;
        let cancel = subscriber
            .as_ref()
            .filter(|subscriber| subscriber.id == owner && !subscriber.cancel.is_cancelled())
            .map(|subscriber| subscriber.cancel.clone())
            .ok_or_else(|| error("channel_closed", "接口工作区连接已关闭"))?;
        if self.inner.state.lock().owner.as_deref() != Some(owner) {
            return Err(error("channel_closed", "接口工作区连接已关闭"));
        }
        Ok(Owner {
            id: owner.into(),
            node: node.into(),
            collection: definition.node.collection_id,
            cancel,
            reservation,
        })
    }
    pub(in crate::modules::api_collections) async fn run_script_code(
        &self,
        request: &StartCollectionHttpRequest,
        context: &Arc<RunContext>,
        input: Vec<u8>,
    ) -> AppResult<crate::modules::api_collections::python::process::Output> {
        let mut owner = self
            .python_owner(&request.owner_id, &request.node_id)
            .await?;
        owner.cancel = context.cancel.clone();
        self.python()?.run_code(owner, input).await
    }
    pub async fn discover_python(
        &self,
        owner: String,
        node: String,
        refresh: bool,
    ) -> AppResult<CollectionPythonDiscovery> {
        let reservation = self.python_owner(&owner, &node).await?;
        self.python()?.discover(reservation, refresh).await
    }
    pub async fn python_environment(
        &self,
        owner: String,
        node: String,
    ) -> AppResult<Option<CollectionPythonEnvironment>> {
        let reservation = self.python_owner(&owner, &node).await?;
        self.python()?.status(reservation).await
    }
    pub async fn prepare_python(
        &self,
        request: PrepareCollectionPythonRequest,
    ) -> AppResult<CollectionPythonEnvironment> {
        let reservation = self
            .python_owner(&request.owner_id, &request.node_id)
            .await?;
        self.python()?
            .prepare(reservation, request.candidate_id, request.rebuild)
            .await
    }
    pub async fn clear_python(&self, owner: String, node: String) -> AppResult<()> {
        let reservation = self.python_owner(&owner, &node).await?;
        self.python()?.clear(reservation).await
    }
    pub async fn cancel_python(&self, owner: String, node: String) -> AppResult<()> {
        let _reservation = self.python_owner(&owner, &node).await?;
        self.python()?.stop_nodes(&HashSet::from([node])).await;
        Ok(())
    }
}
