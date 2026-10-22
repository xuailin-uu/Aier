//! Bounded Redis topology: one socket per primary, at most eight primaries.
//! Discovered replicas never receive writes. Unknown redirection targets require
//! reconnecting rather than opening unaccounted sockets or retrying writes.
use super::{COMMAND_TIMEOUT, redis_error};
use crate::error::{AppErrorDto, AppResult};
use redis::{Arg, FromRedisValue, Value, aio::MultiplexedConnection};

pub(super) struct RedisNode {
    pub host: String,
    pub port: u16,
    pub slots: Vec<(u16, u16)>,
    pub io: MultiplexedConnection,
}
impl RedisNode {
    pub fn new(host: String, port: u16, io: MultiplexedConnection) -> Self {
        Self {
            host,
            port,
            io,
            slots: vec![],
        }
    }
}
pub(super) struct RedisIo {
    pub nodes: Vec<RedisNode>,
    pub cluster: bool,
    pub active: usize,
}
impl RedisIo {
    pub async fn request<T: FromRedisValue>(
        &mut self,
        command: &redis::Cmd,
    ) -> redis::RedisResult<T> {
        let args = command.args_iter();
        let name = match args.clone().next() {
            Some(Arg::Simple(name)) => name,
            _ => b"",
        };
        let key = match args.clone().nth(1) {
            Some(Arg::Simple(key)) => Some(key),
            _ => None,
        };
        let slot = if self.cluster && name != b"SCAN" {
            key.map(key_slot)
        } else {
            None
        };
        let mut index = slot
            .and_then(|slot| {
                self.nodes.iter().position(|node| {
                    node.slots
                        .iter()
                        .any(|(start, end)| *start <= slot && slot <= *end)
                })
            })
            .unwrap_or(self.active);
        for attempt in 0..3 {
            match command.query_async(&mut self.nodes[index].io).await {
                Ok(value) => return Ok(value),
                Err(error) if self.cluster && attempt < 2 => {
                    let Some((address, _)) = error.redirect_node() else {
                        return Err(error);
                    };
                    let Some(next) = self.nodes.iter().position(|node| {
                        address == format!("{}:{}", node.host, node.port)
                            || address == format!("[{}]:{}", node.host, node.port)
                    }) else {
                        return Err(error);
                    };
                    index = next;
                    if error.kind() == redis::ErrorKind::Server(redis::ServerErrorKind::Ask) {
                        let _: String = redis::cmd("ASKING")
                            .query_async(&mut self.nodes[index].io)
                            .await?;
                    }
                }
                Err(error) => return Err(error),
            }
        }
        Err(redis::RedisError::from((
            redis::ErrorKind::Client,
            "Redis redirection budget exhausted",
        )))
    }
}

pub(super) struct ClusterEndpoint {
    pub host: String,
    pub port: u16,
    pub slots: Vec<(u16, u16)>,
}
pub(super) async fn cluster_nodes(
    io: &mut MultiplexedConnection,
    seed_host: &str,
) -> AppResult<Vec<ClusterEndpoint>> {
    let slots: Vec<Vec<Value>> = tokio::time::timeout(
        COMMAND_TIMEOUT,
        redis::cmd("CLUSTER").arg("SLOTS").query_async(io),
    )
    .await
    .map_err(|_| topology_error())?
    .map_err(redis_error)?;
    if slots.is_empty() || slots.len() > 16384 {
        return Err(topology_error());
    }
    let mut endpoints: Vec<ClusterEndpoint> = vec![];
    for row in slots {
        let [start, end, primary, ..] = row.as_slice() else {
            return Err(topology_error());
        };
        let start: u16 = redis::from_redis_value(start.clone()).map_err(|_| topology_error())?;
        let end: u16 = redis::from_redis_value(end.clone()).map_err(|_| topology_error())?;
        if start > end || end >= 16384 {
            return Err(topology_error());
        }
        let primary: Vec<Value> =
            redis::from_redis_value(primary.clone()).map_err(|_| topology_error())?;
        let [host, port, ..] = primary.as_slice() else {
            return Err(topology_error());
        };
        let host: Option<String> =
            redis::from_redis_value(host.clone()).map_err(|_| topology_error())?;
        let host = host
            .filter(|host| !host.is_empty())
            .unwrap_or_else(|| seed_host.to_owned());
        let port: u16 = redis::from_redis_value(port.clone()).map_err(|_| topology_error())?;
        validate_endpoint(&host, port)?;
        if let Some(endpoint) = endpoints
            .iter_mut()
            .find(|endpoint| endpoint.host == host && endpoint.port == port)
        {
            endpoint.slots.push((start, end));
        } else {
            if endpoints.len() >= 8 {
                return Err(AppErrorDto::new(
                    "database.limit_exceeded",
                    "Redis 集群主节点超过 8 个连接预算",
                ));
            }
            endpoints.push(ClusterEndpoint {
                host,
                port,
                slots: vec![(start, end)],
            });
        }
    }
    Ok(endpoints)
}
pub(super) async fn sentinel_master(
    io: &mut MultiplexedConnection,
    master: &str,
) -> AppResult<(String, u16)> {
    let address: Option<(String, u16)> = redis::cmd("SENTINEL")
        .arg("get-master-addr-by-name")
        .arg(master)
        .query_async(io)
        .await
        .map_err(redis_error)?;
    let (host, port) = address
        .ok_or_else(|| AppErrorDto::new("database.not_found", "哨兵没有找到该主节点名称"))?;
    validate_endpoint(&host, port)?;
    Ok((host, port))
}
fn validate_endpoint(host: &str, port: u16) -> AppResult<()> {
    if host.is_empty()
        || host.len() > 253
        || host.chars().any(|ch| ch.is_whitespace() || ch.is_control())
        || port == 0
    {
        Err(topology_error())
    } else {
        Ok(())
    }
}
fn topology_error() -> AppErrorDto {
    AppErrorDto::new(
        "database.connection_failed",
        "Redis 拓扑响应无效，请检查节点配置与可访问地址",
    )
}
// Redis Cluster uses CRC16/XMODEM and the first nonempty {...} hash tag.
fn key_slot(key: &[u8]) -> u16 {
    let tagged = key
        .iter()
        .position(|byte| *byte == b'{')
        .and_then(|start| {
            let rest = &key[start + 1..];
            rest.iter()
                .position(|byte| *byte == b'}')
                .filter(|end| *end > 0)
                .map(|end| &rest[..end])
        })
        .unwrap_or(key);
    let mut crc = 0_u16;
    for byte in tagged {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc % 16384
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cluster_slots_follow_redis_hash_tags() {
        assert_eq!(key_slot(b"123456789"), 12739);
        assert_eq!(
            key_slot(b"{user1000}.following"),
            key_slot(b"{user1000}.followers")
        );
        assert_eq!(key_slot(b"foo{bar}{zap}"), key_slot(b"bar"));
        assert_ne!(key_slot(b"foo{}{bar}"), key_slot(b"bar"));
    }
}
