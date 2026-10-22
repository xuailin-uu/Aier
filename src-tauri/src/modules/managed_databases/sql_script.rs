use crate::error::{AppErrorDto, AppResult};
use std::collections::VecDeque;

const MAX_STATEMENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_STATEMENTS: u32 = 100_000;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SqlStatement {
    pub line: u64,
    pub sql: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Normal,
    SingleQuote,
    DoubleQuote,
    Backtick,
    LineComment,
    BlockComment,
}

pub(super) struct SqlSplitter {
    pending: VecDeque<u8>,
    statement: Vec<u8>,
    state: State,
    line: u64,
    statement_line: u64,
    count: u32,
    no_backslash_escapes: bool,
    escaped: bool,
    quote_pending: bool,
    block_first: bool,
    line_start: bool,
    line_word: Vec<u8>,
}

impl SqlSplitter {
    pub(super) fn new(no_backslash_escapes: bool) -> Self {
        Self {
            pending: VecDeque::with_capacity(3),
            statement: Vec::new(),
            state: State::Normal,
            line: 1,
            statement_line: 1,
            count: 0,
            no_backslash_escapes,
            escaped: false,
            quote_pending: false,
            block_first: false,
            line_start: true,
            line_word: Vec::with_capacity(10),
        }
    }

    pub(super) fn feed(
        &mut self,
        bytes: &[u8],
        mut emit: impl FnMut(SqlStatement) -> AppResult<()>,
    ) -> AppResult<()> {
        self.pending.extend(bytes.iter().copied());
        self.process(false, &mut emit)
    }

    pub(super) fn finish(
        &mut self,
        mut emit: impl FnMut(SqlStatement) -> AppResult<()>,
    ) -> AppResult<u32> {
        self.process(true, &mut emit)?;
        if matches!(
            self.line_word.as_slice(),
            b"DELIMITER" | b"SOURCE" | b"SYSTEM" | b"TEE" | b"PROMPT"
        ) {
            return Err(unsupported("SQL 文件包含不支持的 MySQL 命令行指令"));
        }
        if matches!(
            self.state,
            State::SingleQuote | State::DoubleQuote | State::Backtick | State::BlockComment
        ) {
            return Err(file_error(
                "database.file_invalid_sql",
                "SQL 文件包含未闭合的字符串或注释",
            ));
        }
        self.finish_statement(&mut emit)?;
        Ok(self.count)
    }

    fn process(
        &mut self,
        final_chunk: bool,
        emit: &mut impl FnMut(SqlStatement) -> AppResult<()>,
    ) -> AppResult<()> {
        while let Some(&byte) = self.pending.front() {
            match self.state {
                State::Normal => {
                    if byte == b'/' {
                        if self.pending.len() < 2 && !final_chunk {
                            break;
                        }
                        if self.pending.get(1) == Some(&b'*') {
                            self.take_append(emit)?;
                            self.take_append(emit)?;
                            self.state = State::BlockComment;
                            self.block_first = true;
                            continue;
                        }
                    }
                    if byte == b'-' {
                        if self.pending.len() < 2 && !final_chunk {
                            break;
                        }
                        if self.pending.get(1) == Some(&b'-') {
                            if self.pending.len() < 3 && !final_chunk {
                                break;
                            }
                            if self.pending.get(2).is_some_and(|next| {
                                next.is_ascii_whitespace() || next.is_ascii_control()
                            }) {
                                self.take_append(emit)?;
                                self.take_append(emit)?;
                                self.take_append(emit)?;
                                self.state = State::LineComment;
                                continue;
                            }
                        }
                    }
                    if byte == b'\\' && self.line_start && self.pending.get(1) == Some(&b'!') {
                        return Err(unsupported("SQL 文件不能包含命令行 Shell 操作"));
                    }
                    if matches!(byte, b'\'' | b'"' | b'`') {
                        self.take_append(emit)?;
                        self.state = match byte {
                            b'\'' => State::SingleQuote,
                            b'"' => State::DoubleQuote,
                            _ => State::Backtick,
                        };
                        continue;
                    }
                    if byte == b'#' {
                        self.take_append(emit)?;
                        self.state = State::LineComment;
                        continue;
                    }
                    if byte == b';' {
                        self.take_append(emit)?;
                        self.finish_statement(emit)?;
                        continue;
                    }
                    self.take_append(emit)?;
                }
                State::SingleQuote | State::DoubleQuote | State::Backtick => {
                    let quote = match self.state {
                        State::SingleQuote => b'\'',
                        State::DoubleQuote => b'"',
                        _ => b'`',
                    };
                    if self.quote_pending {
                        if byte == quote {
                            self.take_append(emit)?;
                            self.quote_pending = false;
                            continue;
                        }
                        self.quote_pending = false;
                        self.state = State::Normal;
                        continue;
                    }
                    if self.escaped {
                        self.take_append(emit)?;
                        self.escaped = false;
                        continue;
                    }
                    if byte == b'\\' && !self.no_backslash_escapes && self.state != State::Backtick
                    {
                        self.take_append(emit)?;
                        self.escaped = true;
                        continue;
                    }
                    if byte == quote {
                        if self.pending.len() < 2 && !final_chunk {
                            break;
                        }
                        if self.pending.get(1) == Some(&quote) {
                            self.take_append(emit)?;
                            self.take_append(emit)?;
                            continue;
                        }
                        self.take_append(emit)?;
                        self.state = State::Normal;
                        continue;
                    }
                    self.take_append(emit)?;
                }
                State::LineComment => {
                    self.take_append(emit)?;
                    if byte == b'\n' {
                        self.state = State::Normal;
                    }
                }
                State::BlockComment => {
                    if self.block_first {
                        self.block_first = false;
                        if byte == b'!' {
                            return Err(unsupported("SQL 文件不能包含 MySQL 条件执行注释"));
                        }
                    }
                    if byte == b'*' {
                        if self.pending.len() < 2 && !final_chunk {
                            break;
                        }
                        self.take_append(emit)?;
                        if self.pending.front() == Some(&b'/') {
                            self.take_append(emit)?;
                            self.state = State::Normal;
                        }
                    } else {
                        self.take_append(emit)?;
                    }
                }
            }
        }
        if final_chunk && !self.pending.is_empty() {
            while !self.pending.is_empty() {
                self.take_append(emit)?;
            }
        }
        Ok(())
    }

    fn take_append(
        &mut self,
        _emit: &mut impl FnMut(SqlStatement) -> AppResult<()>,
    ) -> AppResult<()> {
        let byte = self
            .pending
            .pop_front()
            .ok_or_else(|| file_error("database.file_invalid_sql", "SQL 分隔符状态无效"))?;
        self.append(byte)
    }

    fn append(&mut self, byte: u8) -> AppResult<()> {
        if self.statement.is_empty() && !byte.is_ascii_whitespace() {
            self.statement_line = self.line;
        }
        self.statement.push(byte);
        if self.statement.len() > MAX_STATEMENT_BYTES {
            return Err(limit("单条 SQL 超过 4 MiB 上限"));
        }
        if byte == b'\n' {
            if matches!(
                self.line_word.as_slice(),
                b"DELIMITER" | b"SOURCE" | b"SYSTEM" | b"TEE" | b"PROMPT"
            ) {
                return Err(unsupported("SQL 文件包含不支持的 MySQL 命令行指令"));
            }
            self.line = self.line.saturating_add(1);
            self.line_start = matches!(self.state, State::Normal | State::LineComment);
            self.line_word.clear();
            return Ok(());
        }
        if self.line_start {
            if byte.is_ascii_whitespace() {
                if !self.line_word.is_empty() {
                    if matches!(
                        self.line_word.as_slice(),
                        b"DELIMITER" | b"SOURCE" | b"SYSTEM" | b"TEE" | b"PROMPT"
                    ) {
                        return Err(unsupported("SQL 文件包含不支持的 MySQL 命令行指令"));
                    }
                    self.line_start = false;
                }
                return Ok(());
            }
            if byte.is_ascii_alphanumeric() || byte == b'_' {
                self.line_word.push(byte.to_ascii_uppercase());
                if self.line_word.len() > 16 {
                    self.line_start = false;
                }
                return Ok(());
            }
            if !self.line_word.is_empty()
                && matches!(
                    self.line_word.as_slice(),
                    b"DELIMITER" | b"SOURCE" | b"SYSTEM" | b"TEE" | b"PROMPT"
                )
            {
                return Err(unsupported("SQL 文件包含不支持的 MySQL 命令行指令"));
            }
            self.line_start = false;
        }
        Ok(())
    }

    fn finish_statement(
        &mut self,
        emit: &mut impl FnMut(SqlStatement) -> AppResult<()>,
    ) -> AppResult<()> {
        if self
            .statement
            .iter()
            .any(|byte| !byte.is_ascii_whitespace())
        {
            let bytes = std::mem::take(&mut self.statement);
            let sql = String::from_utf8(bytes)
                .map_err(|_| file_error("database.file_invalid_encoding", "SQL 文件编码无效"))?;
            validate_statement(&sql)?;
            self.count = self.count.saturating_add(1);
            if self.count > MAX_STATEMENTS {
                return Err(limit("SQL 文件超过 100000 条语句上限"));
            }
            emit(SqlStatement {
                line: self.statement_line,
                sql,
            })?;
        } else {
            self.statement.clear();
        }
        self.statement_line = self.line;
        Ok(())
    }
}

fn validate_statement(sql: &str) -> AppResult<()> {
    let words = keywords(sql, 128);
    if words.first().is_some_and(|word| word == "LOAD")
        && words.get(1).is_some_and(|word| word == "DATA")
        && words.get(2).is_some_and(|word| word == "LOCAL")
        && words.get(3).is_some_and(|word| word == "INFILE")
    {
        return Err(unsupported("SQL 文件不能使用本地文件导入回调"));
    }
    if words.first().is_some_and(|word| word == "SET") && words.contains(&"SQL_MODE".into()) {
        return Err(unsupported("SQL 文件不能在执行中更改 SQL_MODE"));
    }
    let object_start = match words.first().map(String::as_str) {
        Some("CREATE") | Some("ALTER") | Some("DROP") => 1,
        _ => return Ok(()),
    };
    let object = words[object_start..].iter().find(|word| {
        matches!(
            word.as_str(),
            "TABLE"
                | "VIEW"
                | "DATABASE"
                | "SCHEMA"
                | "INDEX"
                | "PROCEDURE"
                | "FUNCTION"
                | "TRIGGER"
                | "EVENT"
        )
    });
    if object.is_some_and(|word| {
        matches!(
            word.as_str(),
            "PROCEDURE" | "FUNCTION" | "TRIGGER" | "EVENT"
        )
    }) {
        return Err(unsupported("当前不支持导入存储程序、触发器或事件"));
    }
    Ok(())
}

pub(super) fn keywords(sql: &str, limit: usize) -> Vec<String> {
    let bytes = sql.as_bytes();
    let mut words = Vec::new();
    let mut index = 0;
    let mut line_comment = false;
    let mut block_comment = false;
    let mut quote = None;
    while index < bytes.len() && words.len() < limit {
        let byte = bytes[index];
        let next = bytes.get(index + 1).copied();
        if line_comment {
            line_comment = byte != b'\n';
            index += 1;
            continue;
        }
        if block_comment {
            if byte == b'*' && next == Some(b'/') {
                block_comment = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if let Some(delimiter) = quote {
            if byte == b'\\' {
                index = (index + 2).min(bytes.len());
            } else if byte == delimiter && next == Some(delimiter) {
                index += 2;
            } else if byte == delimiter {
                quote = None;
                index += 1;
            } else {
                index += 1;
            }
            continue;
        }
        if byte == b'#'
            || (byte == b'-'
                && next == Some(b'-')
                && bytes
                    .get(index + 2)
                    .is_some_and(|next| next.is_ascii_whitespace() || next.is_ascii_control()))
        {
            line_comment = true;
            index += if byte == b'#' { 1 } else { 2 };
        } else if byte == b'/' && next == Some(b'*') {
            block_comment = true;
            index += 2;
        } else if matches!(byte, b'\'' | b'"' | b'`') {
            quote = Some(byte);
            index += 1;
        } else if byte.is_ascii_alphabetic() || byte == b'_' {
            let start = index;
            index += 1;
            while bytes
                .get(index)
                .is_some_and(|value| value.is_ascii_alphanumeric() || *value == b'_')
            {
                index += 1;
            }
            words.push(String::from_utf8_lossy(&bytes[start..index]).to_ascii_uppercase());
        } else {
            index += 1;
        }
    }
    words
}

fn file_error(code: &str, message: &str) -> AppErrorDto {
    AppErrorDto::new(code, message)
}
fn unsupported(message: &str) -> AppErrorDto {
    file_error("database.unsupported_operation", message)
}
fn limit(message: &str) -> AppErrorDto {
    file_error("database.limit_exceeded", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(sql: &str, no_backslash_escapes: bool) -> AppResult<Vec<SqlStatement>> {
        let mut splitter = SqlSplitter::new(no_backslash_escapes);
        let mut statements = Vec::new();
        splitter.feed(sql.as_bytes(), |statement| {
            statements.push(statement);
            Ok(())
        })?;
        splitter.finish(|statement| {
            statements.push(statement);
            Ok(())
        })?;
        Ok(statements)
    }

    #[test]
    fn splits_only_outside_quotes_and_comments_and_tracks_source_lines() {
        let statements = parse(
            "-- note\nINSERT INTO t VALUES ('a;b', 'c\\';d'); # ;\nSELECT `semi;colon` /* ; */;",
            false,
        )
        .expect("split");
        assert_eq!(statements.len(), 2, "{statements:?}");
        assert_eq!(statements[0].line, 1);
        assert!(statements[0].sql.contains("'a;b'"));
        assert!(statements[1].sql.contains("`semi;colon`"));
    }

    #[test]
    fn rejects_unsupported_client_and_server_program_features_before_execution() {
        for sql in [
            "DELIMITER $$\n",
            "/*!80000 SET @x=1 */;",
            "CREATE DEFINER='u'@'h' PROCEDURE p() BEGIN SELECT 1; END;",
            "CREATE TRIGGER t BEFORE INSERT ON x FOR EACH ROW SET @a=1;",
            "LOAD DATA LOCAL INFILE 'x' INTO TABLE t;",
            "SOURCE other.sql",
        ] {
            assert!(parse(sql, false).is_err(), "accepted {sql}");
        }
    }

    #[test]
    fn permits_keywords_inside_strings_and_comments_and_handles_no_backslash_mode() {
        assert!(
            parse(
                "SELECT 'CREATE PROCEDURE; DELIMITER $$'; /* LOAD DATA LOCAL INFILE */ SELECT 2;",
                false
            )
            .is_ok()
        );
        assert!(parse("SELECT 'a\\'; SELECT 2", false).is_err());
        assert_eq!(
            parse("SELECT 'a\\'; SELECT 2", true)
                .expect("no-backslash mode")
                .len(),
            2
        );
    }
}
