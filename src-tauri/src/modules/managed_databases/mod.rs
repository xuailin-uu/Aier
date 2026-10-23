pub mod domain;
pub mod mongo;
mod mongo_handshake;
pub mod redis;
mod service;

pub use mongo::{
    MongoAggregateRequest, MongoCollectionMutationRequest, MongoCollectionRequest,
    MongoCollectionView, MongoDocumentMutation, MongoDocumentMutationRequest,
    MongoDocumentMutationResult, MongoDocumentPage, MongoDocumentPageRequest,
    MongoIndexListRequest, MongoIndexMutationRequest, MongoIndexView,
};
pub use redis::{RedisCommandRequest, RedisCommandResult, RedisKeyPage, RedisKeyPageRequest};
pub use service::ManagedDatabaseService;

#[cfg(test)]
mod object_tests;
#[cfg(test)]
mod transport_tests;

mod query_plan;

#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
mod file_transfer;
mod metadata;
mod operations;
mod postgres;
mod postgres_schema;
#[path = "postgres_table.rs"]
mod postgres_table;
mod query;
mod query_values;
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
mod sql_script;
mod sqlite;
mod sqlite_schema;

mod transaction;

mod table_domain;
mod table_metadata;
mod table_schema;

mod table_edit;
mod table_values;

mod ssh_config;

mod cli;
