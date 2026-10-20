use super::domain::*;
use crate::error::{AppErrorDto, AppResult};

// Never change autocommit while a transaction is active: MySQL would commit it.
// These fixed statements run through the same owned session worker as queries.
pub(super) fn command(
    action: DatabaseTransactionAction,
    status: DatabaseTransactionStatus,
) -> AppResult<&'static str> {
    use DatabaseTransactionAction::*;
    let active = status.state == DatabaseTransactionState::Active;
    match action {
        Begin if active => Err(AppErrorDto::new(
            "database.transaction_active",
            "当前事务尚未结束，请先提交或回滚",
        )),
        SetAutoCommit | SetManual if active => Err(AppErrorDto::new(
            "database.transaction_active",
            "切换模式前必须先提交或回滚，防止隐式提交",
        )),
        Commit | Rollback if !active => Err(AppErrorDto::new(
            "database.no_transaction",
            "当前没有活动事务",
        )),
        Begin => Ok("START TRANSACTION"),
        Commit => Ok("COMMIT"),
        Rollback => Ok("ROLLBACK"),
        SetAutoCommit => Ok("SET SESSION autocommit=1"),
        SetManual => Ok("SET SESSION autocommit=0"),
    }
}
