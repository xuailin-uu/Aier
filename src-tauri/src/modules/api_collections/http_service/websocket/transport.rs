use super::*;
use crate::modules::api_collections::{
    http_connection,
    protocol::{CollectionHttpMethod, CollectionProtocol},
    websocket_io::HandshakeIo,
};
use futures::{SinkExt, StreamExt};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, client::IntoClientRequest, protocol::WebSocketConfig},
};

fn socket_error(error: tokio_tungstenite::tungstenite::Error) -> crate::error::AppErrorDto {
    match error {
        tokio_tungstenite::tungstenite::Error::Capacity(_) => {
            error_dto("ws_message_limit", "WebSocket 对端消息超过 1 MiB")
        }
        _ => error_dto("ws_protocol_failed", "WebSocket 握手、协议或连接异常"),
    }
}
fn error_dto(code: &str, message: &str) -> crate::error::AppErrorDto {
    error(code, message)
}

async fn close(socket: &mut WebSocketStream<HandshakeIo>) {
    // One shared grace period covers the close frame and peer acknowledgment.
    let _ = tokio::time::timeout(Duration::from_millis(250), async {
        socket.close(None).await?;
        while let Some(message) = socket.next().await {
            if matches!(message?, Message::Close(_)) {
                break;
            }
        }
        Ok::<_, tokio_tungstenite::tungstenite::Error>(())
    })
    .await;
}

impl CollectionHttpService {
    pub(super) async fn run_websocket(
        &self,
        request: StartCollectionWsRequest,
        context: Arc<RunContext>,
        mut receiver: mpsc::Receiver<Queued>,
        registration: String,
        done: CancellationToken,
        slot: OwnedSemaphorePermit,
    ) {
        let id = request.session_id.clone();
        let outcome=std::panic::AssertUnwindSafe(async {
            let variables=self.inner.repository.variable_resolver(request.configuration.environment_id.as_deref()).await?;
            let request_url=request.url.clone();
            let (variables, mut target)=context.blocking(move || {
                let mut variables=variables.freeze()?;
                let target=super::super::super::protocol::validate_target(&variables.resolve(&request_url)?,true)?;
                Ok((variables,target))
            }).await?;
            let scheme=if target.scheme()=="wss"{"https"}else{"http"};target.set_scheme(scheme).map_err(|_|error("invalid_url","WebSocket 地址协议无效"))?;
            let mut http=super::super::super::body::CollectionHttpConfiguration::default();http.settings.follow_debug=request.follow_debug;
            let snapshot=StartCollectionHttpRequest{owner_id:request.owner_id.clone(),execution_id:id.clone(),node_id:request.node_id.clone(),expected_revision:request.expected_revision,method:CollectionHttpMethod::Get,url:target.to_string(),configuration:request.configuration,http:Some(http)};
            let mut prepared=super::super::super::http_transport::prepare(&self.inner.repository,&snapshot,&context,Some(variables.clone())).await?;
            let redactor=prepared.redactor.take().map(Arc::new);
            let route=self.route(&prepared.url,&prepared.settings,&request.node_id,&id,false,redactor.clone()).await?;
            let capture_stopped=route.as_ref().map(|route|route.cancel.clone()).unwrap_or_default();*context.route.lock()=route;
            let mut ws_url=prepared.url.clone();let scheme=if ws_url.scheme()=="https"{"wss"}else{"ws"};ws_url.set_scheme(scheme).map_err(|_|error("invalid_url","WebSocket 地址协议无效"))?;
            let mut upgrade=ws_url.as_str().into_client_request().map_err(|_|error("invalid_url","无法建立 WebSocket 握手"))?;
            for(name,value)in &prepared.headers {if !super::super::super::websocket::managed_header(name.as_str()) {upgrade.headers_mut().append(name.clone(),value.clone());}}
            let options=http_connection::Options{protocol:CollectionProtocol::Http11,verify_ssl:true,manual_http1:false};
            let handshake=async {
                let(stream,_,absolute)=http_connection::connect(&prepared.url,&context,options,false).await?;
                let io=HandshakeIo::new(stream,absolute.then(||prepared.url.to_string()));
                let config=WebSocketConfig::default().read_buffer_size(4096).write_buffer_size(0).max_write_buffer_size(MAX_WS_MESSAGE_BYTES+64).max_message_size(Some(MAX_WS_MESSAGE_BYTES)).max_frame_size(Some(MAX_WS_MESSAGE_BYTES));
                tokio_tungstenite::client_async_with_config(upgrade,io,Some(config)).await.map_err(socket_error)
            };
            let (mut socket,response)=tokio::select!{biased;
                _=context.cancel.cancelled()=>return Ok(()),
                _=capture_stopped.cancelled()=>return Err(error("capture_stopped","调试捕获已停止，WebSocket 已结束")),
                result=tokio::time::timeout(Duration::from_secs(10),handshake)=>result.map_err(|_|error("ws_handshake_timeout","WebSocket 握手超过 10 秒"))??,
            };
            if response.headers().contains_key("sec-websocket-extensions"){return Err(error("ws_extension_unsupported","WebSocket 对端返回了未协商的扩展"));}
            let header_bytes:usize=response.headers().iter().map(|(name,value)|name.as_str().len()+value.len()).sum();
            if response.headers().len()>MAX_HTTP_HEADERS||header_bytes>MAX_HTTP_HEADER_BYTES{return Err(error("header_limit","WebSocket 握手响应头超过上限"));}
            let headers=response.headers().iter().map(|(name,value)|{
                let (bytes,_,_)=super::super::super::http_transport::redact(value.as_bytes(),redactor.as_deref(),8192);
                CollectionHttpHeader{name:name.to_string(),value:if super::super::super::configuration::sensitive_key(name.as_str()){"<redacted>".into()}else{String::from_utf8_lossy(&bytes).into_owned()}}
            }).collect();
            self.ws_update(&id,|session|{session.meta.state=CollectionWsState::Connected;session.variables=Some(Arc::new(variables));session.handshake=Some(CollectionWsHandshake{headers,script_output:context.script_output.lock().clone()});});
            drop(snapshot);drop(prepared);
            let result=async {loop {
                tokio::select!{biased;
                    _=context.cancel.cancelled()=>break Ok(()),
                    _=capture_stopped.cancelled()=>break Err(error("capture_stopped","调试捕获已停止，WebSocket 已结束")),
                    next=socket.next()=>{
                        match next {
                            Some(Ok(Message::Text(text)))=>self.ws_record(&id,CollectionWsDirection::Received,CollectionWsFrame::Text,bytes::Bytes::copy_from_slice(text.as_bytes()),redactor.clone(),&context).await?,
                            Some(Ok(Message::Binary(bytes)))=>self.ws_record(&id,CollectionWsDirection::Received,CollectionWsFrame::Binary,bytes.clone(),redactor.clone(),&context).await?,
                            Some(Ok(Message::Ping(bytes)))=>{
                                self.ws_record(&id,CollectionWsDirection::Received,CollectionWsFrame::Ping,bytes.clone(),redactor.clone(),&context).await?;
                                let flushed=tokio::select!{biased;_=context.cancel.cancelled()=>break Ok(()),_=capture_stopped.cancelled()=>break Err(error("capture_stopped","调试捕获已停止")),result=tokio::time::timeout(Duration::from_secs(5),socket.flush())=>result.map_err(|_|error("ws_write_timeout","WebSocket 写入超过 5 秒"))?};
                                flushed.map_err(socket_error)?;self.ws_record(&id,CollectionWsDirection::Sent,CollectionWsFrame::Pong,bytes.clone(),redactor.clone(),&context).await?;
                            },
                            Some(Ok(Message::Pong(bytes)))=>self.ws_record(&id,CollectionWsDirection::Received,CollectionWsFrame::Pong,bytes.clone(),redactor.clone(),&context).await?,
                            Some(Ok(Message::Close(frame)))=>{let text=frame.map(|frame|format!("{} {}",u16::from(frame.code),frame.reason)).unwrap_or_default();self.ws_record(&id,CollectionWsDirection::Received,CollectionWsFrame::Close,bytes::Bytes::copy_from_slice(text.as_bytes()),redactor.clone(),&context).await?;break Ok(());},
                            Some(Ok(Message::Frame(_)))=>break Err(error("ws_protocol_failed","WebSocket 返回了不支持的原始帧")),
                            Some(Err(cause))=>break Err(socket_error(cause)),
                            None=>break Ok(()),
                        }
                    },
                    queued=receiver.recv()=>{
                        let Some(queued)=queued else{break Ok(());};let bytes=bytes::Bytes::from(queued.data);
                        let message=match queued.frame{CollectionWsFrame::Text=>Message::Text(tokio_tungstenite::tungstenite::Utf8Bytes::try_from(bytes.clone()).map_err(|_|error("ws_invalid_text","文本消息不是有效 UTF-8"))?),_=>Message::Binary(bytes.clone())};
                        let sent=tokio::select!{biased;_=context.cancel.cancelled()=>break Ok(()),_=capture_stopped.cancelled()=>break Err(error("capture_stopped","调试捕获已停止")),result=tokio::time::timeout(Duration::from_secs(5),socket.send(message))=>result.map_err(|_|error("ws_write_timeout","WebSocket 写入超过 5 秒"))?};
                        sent.map_err(socket_error)?;self.ws_record(&id,CollectionWsDirection::Sent,queued.frame,bytes.clone(),redactor.clone(),&context).await?;
                    }
                }
            }}.await;
            self.ws_update(&id,|session|session.meta.state=CollectionWsState::Closing);close(&mut socket).await;result
        }).catch_unwind().await.unwrap_or_else(|_|Err(error("worker_failed","WebSocket 任务异常结束")));
        self.ws_update(&id, |session| {
            session.meta.state = CollectionWsState::Closing;
            session.sender.take();
            session.variables.take();
        });
        receiver.close();
        drop(receiver);
        context.cleanup.cancel();
        context.auxiliary.close().await;
        context.setup_jobs.close();
        context.setup_jobs.wait().await;
        context.follow_registrations.lock().clear();
        context.route.lock().take();
        let failed = outcome.is_err() && !context.cancel.is_cancelled();
        self.ws_update(&id, |session| {
            session.meta.duration_ms = session
                .started
                .elapsed()
                .as_millis()
                .min(u128::from(u32::MAX)) as u32;
            session.meta.state = if outcome.is_ok() || context.cancel.is_cancelled() {
                CollectionWsState::Disconnected
            } else {
                CollectionWsState::Failed
            };
            session.meta.error = if context.cancel.is_cancelled() {
                None
            } else {
                outcome.err()
            };
            session.context.take();
            session.seen.clear();
            if session.handshake.is_none() && context.script_output.lock().is_some() {
                session.handshake = Some(CollectionWsHandshake {
                    headers: vec![],
                    script_output: context.script_output.lock().clone(),
                });
            }
        });
        self.inner.tasks.set_state(
            &registration,
            if context.cancel.is_cancelled() {
                TaskState::Cancelled
            } else if failed {
                TaskState::Failed
            } else {
                TaskState::Completed
            },
        );
        self.inner.tasks.remove(&registration);
        drop(slot);
        done.cancel();
        self.inner.changed.notify_one();
    }
}
