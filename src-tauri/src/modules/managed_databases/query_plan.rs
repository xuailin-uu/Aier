use super::domain::invalid;
use crate::error::{AppErrorDto, AppResult};
use sqlparser::{
    ast::{Expr, ObjectType, Query, Select, Statement, Visit, Visitor},
    dialect::{MySqlDialect, PostgreSqlDialect, SQLiteDialect},
    keywords::Keyword,
    parser::Parser,
    tokenizer::{Token, Tokenizer},
};
use std::ops::ControlFlow;

struct StatementPolicy {
    writes: bool,
    implicit_commit: bool,
}
impl Visitor for StatementPolicy {
    type Break = ();
    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        let ddl = matches!(
            statement,
            Statement::CreateTable(_)
                | Statement::AlterTable(_)
                | Statement::CreateIndex(_)
                | Statement::CreateView { .. }
                | Statement::DropFunction(_)
                | Statement::CreateDatabase { .. }
                | Statement::Truncate(_)
        );
        let ddl = ddl
            || matches!(
                statement,
                Statement::Drop {
                    object_type: ObjectType::Table
                        | ObjectType::View
                        | ObjectType::Index
                        | ObjectType::Schema
                        | ObjectType::Database,
                    ..
                }
            );
        if self.writes && ddl {
            self.implicit_commit = true;
            return ControlFlow::Continue(());
        }
        if self.writes
            && matches!(
                statement,
                Statement::Insert(_) | Statement::Update(_) | Statement::Delete(_)
            )
        {
            return ControlFlow::Continue(());
        }
        if matches!(
            statement,
            Statement::Query(_)
                | Statement::ShowTables { .. }
                | Statement::ShowColumns { .. }
                | Statement::ShowDatabases { .. }
                | Statement::ShowSchemas { .. }
                | Statement::ShowCreate { .. }
                | Statement::ShowCollation { .. }
                | Statement::ShowCharset(_)
        ) {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }
    fn pre_visit_expr(&mut self, expression: &Expr) -> ControlFlow<()> {
        if let Expr::Function(function) = expression {
            let name = function.name.to_string();
            let name = name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .trim_matches('`')
                .to_ascii_uppercase();
            if ["GET_LOCK", "RELEASE_LOCK", "RELEASE_ALL_LOCKS"].contains(&name.as_str()) {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }
    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if (self.writes || query.locks.is_empty())
            && query.pipe_operators.is_empty()
            && query.settings.is_none()
            && query.format_clause.is_none()
            && query.for_clause.is_none()
        {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }
    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        if select.into.is_none() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }
}

// Run only on the application's bounded blocking pool. Full AST validation
// and token-derived boundaries precede single-statement preparation. Original
// SQL is preserved: formatting must not change escaping or session semantics.
// P3 executes only this supported AST subset under the account's own grants.
// Transaction/session control stays in typed commands; DDL needs explicit consent.
#[cfg(test)]
pub(super) fn plan(sql: &str) -> AppResult<Vec<String>> {
    validate_sql(sql, false, false).map(|plan| plan.statements)
}
pub(super) struct QueryPlan {
    pub text_protocol: Vec<bool>,
    pub statements: Vec<String>,
    pub implicit_commit: bool,
}

pub(super) struct SqliteQueryPlan {
    pub statements: Vec<String>,
    pub writes: bool,
}

struct SqlitePolicy {
    writes: bool,
}
impl Visitor for SqlitePolicy {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        match statement {
            Statement::Query(_) => ControlFlow::Continue(()),
            Statement::Insert(_) | Statement::Update(_) | Statement::Delete(_) => {
                self.writes = true;
                ControlFlow::Continue(())
            }
            Statement::CreateTable(_)
            | Statement::AlterTable(_)
            | Statement::CreateIndex(_)
            | Statement::CreateView { .. }
            | Statement::Drop {
                object_type: ObjectType::Table | ObjectType::View | ObjectType::Index,
                ..
            } => {
                self.writes = true;
                ControlFlow::Continue(())
            }
            _ => ControlFlow::Break(()),
        }
    }

    fn pre_visit_expr(&mut self, expression: &Expr) -> ControlFlow<()> {
        if let Expr::Function(function) = expression {
            let name = function
                .name
                .to_string()
                .rsplit('.')
                .next()
                .unwrap_or("")
                .trim_matches(['"', '`', '[', ']'])
                .to_ascii_lowercase();
            if [
                "load_extension",
                "readfile",
                "writefile",
                "edit",
                "edit3",
                "fts3_tokenizer",
                "zipfile",
            ]
            .contains(&name.as_str())
            {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if query.locks.is_empty()
            && query.pipe_operators.is_empty()
            && query.settings.is_none()
            && query.format_clause.is_none()
            && query.for_clause.is_none()
        {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        if select.into.is_none() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }
}

pub(super) fn sqlite_plan_query(sql: &str, read_only: bool) -> AppResult<SqliteQueryPlan> {
    if sql.trim().is_empty() || sql.len() > 1024 * 1024 || sql.contains('\0') {
        return Err(invalid("sql", "SQL 应为 1 字节至 1 MiB，且不能包含空字符"));
    }
    if sql
        .chars()
        .filter(|character| !character.is_alphanumeric() && *character != '_')
        .take(8193)
        .count()
        > 8192
    {
        return Err(invalid("sql", "SQL 分隔符超过 8192 项资源预算，请缩小语句"));
    }
    let tokens = Tokenizer::new(&SQLiteDialect {}, sql)
        .tokenize_with_location()
        .map_err(|_| invalid("sql", "SQLite SQL 词法无法解析"))?;
    if tokens.len() > 4096 {
        return Err(invalid("sql", "每次 SQL 最多 4096 个词法单元"));
    }
    let mut depth = 0usize;
    for token in &tokens {
        match token.token {
            Token::LParen => {
                depth += 1;
                if depth > 8 {
                    return Err(invalid("sql", "SQL 括号嵌套最多 8 层"));
                }
            }
            Token::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let statements = Parser::new(&SQLiteDialect {})
        .with_recursion_limit(16)
        .with_tokens_with_locations(tokens)
        .parse_statements()
        .map_err(|_| invalid("sql", "SQLite SQL 语法无法解析，或解析深度超过 16 层"))?;
    if statements.len() != 1 {
        return Err(invalid("sql", "SQLite 查询每次只允许执行一条语句"));
    }
    let mut policy = SqlitePolicy { writes: false };
    if statements.visit(&mut policy).is_break() {
        return Err(AppErrorDto::new(
            "database.unsupported_operation",
            "SQLite 当前只开放查询、数据变更和表/视图/索引 DDL；PRAGMA、ATTACH、扩展函数与文件命令不可执行",
        ));
    }
    if read_only && policy.writes {
        return Err(AppErrorDto::new(
            "database.permission_denied",
            "SQLite 连接处于只读模式，不能执行数据或结构变更",
        ));
    }
    Ok(SqliteQueryPlan {
        statements: vec![sql.trim().to_owned()],
        writes: policy.writes,
    })
}
pub(super) fn plan_query(sql: &str, allow_implicit_commit: bool) -> AppResult<QueryPlan> {
    validate_sql(sql, true, allow_implicit_commit)
}

struct PostgresPolicy {
    requires_confirmation: bool,
}
impl Visitor for PostgresPolicy {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        match statement {
            Statement::Query(_)
            | Statement::Insert(_)
            | Statement::Update(_)
            | Statement::Delete(_)
            | Statement::CreateTable(_)
            | Statement::AlterTable(_)
            | Statement::CreateIndex(_)
            | Statement::CreateView { .. }
            | Statement::DropFunction(_)
            | Statement::Truncate(_) => {
                if !matches!(
                    statement,
                    Statement::Query(_)
                        | Statement::Insert(_)
                        | Statement::Update(_)
                        | Statement::Delete(_)
                ) {
                    self.requires_confirmation = true;
                }
                ControlFlow::Continue(())
            }
            Statement::CreateFunction(function) => {
                // Database functions stay in trusted SQL languages; native UDF
                // libraries and server configuration are outside this feature.
                let language = function
                    .language
                    .as_ref()
                    .map(|language| language.value.to_ascii_lowercase());
                if !matches!(language.as_deref(), Some("sql" | "plpgsql"))
                    || function.using.is_some()
                    || !function.set_params.is_empty()
                    || matches!(
                        &function.function_body,
                        Some(sqlparser::ast::CreateFunctionBody::AsBeforeOptions {
                            link_symbol: Some(_),
                            ..
                        })
                    )
                {
                    return ControlFlow::Break(());
                }
                self.requires_confirmation = true;
                ControlFlow::Continue(())
            }
            Statement::Drop {
                object_type:
                    ObjectType::Table | ObjectType::View | ObjectType::Index | ObjectType::Sequence,
                ..
            } => {
                self.requires_confirmation = true;
                ControlFlow::Continue(())
            }
            _ => ControlFlow::Break(()),
        }
    }

    fn pre_visit_expr(&mut self, expression: &Expr) -> ControlFlow<()> {
        if let Expr::Function(function) = expression {
            let name = function.name.to_string();
            let name = name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .trim_matches('"')
                .to_ascii_lowercase();
            if [
                "pg_advisory_lock",
                "pg_advisory_lock_shared",
                "pg_advisory_xact_lock",
                "pg_advisory_xact_lock_shared",
                "pg_cancel_backend",
                "pg_terminate_backend",
                "pg_read_file",
                "pg_read_binary_file",
                "pg_ls_dir",
                "pg_sleep",
            ]
            .contains(&name.as_str())
            {
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if query.pipe_operators.is_empty()
            && query.settings.is_none()
            && query.format_clause.is_none()
            && query.for_clause.is_none()
        {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        if select.into.is_none() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }
}

pub(super) fn postgres_plan_query(sql: &str, allow_implicit_commit: bool) -> AppResult<QueryPlan> {
    if sql.trim().is_empty() || sql.len() > 1024 * 1024 || sql.contains('\0') {
        return Err(invalid("sql", "SQL 应为 1 字节至 1 MiB，且不能包含空字符"));
    }
    if sql
        .chars()
        .filter(|c| !c.is_alphanumeric() && *c != '_')
        .take(8193)
        .count()
        > 8192
    {
        return Err(invalid("sql", "SQL 分隔符超过 8192 项资源预算，请缩小语句"));
    }
    let dialect = PostgreSqlDialect {};
    let tokens = Tokenizer::new(&dialect, sql)
        .tokenize_with_location()
        .map_err(|_| invalid("sql", "PostgreSQL SQL 词法无法解析"))?;
    if tokens.len() > 4096 {
        return Err(invalid("sql", "每次 SQL 最多 4096 个词法单元"));
    }
    let mut depth = 0usize;
    for token in &tokens {
        match token.token {
            Token::LParen => {
                depth += 1;
                if depth > 8 {
                    return Err(invalid("sql", "SQL 括号嵌套最多 8 层"));
                }
            }
            Token::RParen => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let originals = original_statements(sql, &tokens)?;
    let statements = Parser::new(&dialect)
        .with_recursion_limit(16)
        .with_tokens_with_locations(tokens)
        .parse_statements()
        .map_err(|_| invalid("sql", "PostgreSQL SQL 语法无法解析，或解析深度超过 16 层"))?;
    if statements.is_empty() || statements.len() > 16 {
        return Err(invalid("sql", "每次允许 1—16 条语句"));
    }
    let mut policy = PostgresPolicy {
        requires_confirmation: false,
    };
    if statements.visit(&mut policy).is_break() {
        return Err(AppErrorDto::new(
            "database.unsupported_operation",
            "不支持该 PostgreSQL SQL；事务请使用会话工具栏，不允许 COPY、会话设置或服务器文件操作",
        ));
    }
    if originals.len() != statements.len() {
        return Err(invalid("sql", "无法安全识别 SQL 语句边界"));
    }
    if policy.requires_confirmation && !allow_implicit_commit {
        return Err(AppErrorDto::new(
            "database.implicit_commit_confirmation",
            "该 PostgreSQL DDL 会修改数据库结构，执行前请确认；当前查询 Tab 的事务状态也会受影响",
        ));
    }
    Ok(QueryPlan {
        text_protocol: vec![false; originals.len()],
        statements: originals,
        implicit_commit: policy.requires_confirmation,
    })
}
fn mysql_function_sql(
    sql: &str,
    tokens: &[sqlparser::tokenizer::TokenWithSpan],
    allow_implicit_commit: bool,
) -> AppResult<Option<QueryPlan>> {
    let meaningful: Vec<_> = tokens
        .iter()
        .filter(|token| !matches!(token.token, Token::Whitespace(_)))
        .collect();
    let keyword = |index: usize, expected: Keyword| matches!(meaningful.get(index).map(|token| &token.token), Some(Token::Word(word)) if word.keyword == expected);
    if !keyword(0, Keyword::CREATE) || !keyword(1, Keyword::FUNCTION) {
        return Ok(None);
    }
    let error = || {
        invalid(
            "sql",
            "MySQL 函数需要具名参数、返回类型及 RETURN 表达式（可包在 BEGIN / END 中）",
        )
    };
    let dialect = MySqlDialect {};
    let mut parser = Parser::new(&dialect)
        .with_recursion_limit(16)
        .with_tokens_with_locations(tokens.to_vec());
    parser
        .expect_keywords(&[Keyword::CREATE, Keyword::FUNCTION])
        .map_err(|_| error())?;
    parser.parse_object_name(false).map_err(|_| error())?;
    parser.expect_token(&Token::LParen).map_err(|_| error())?;
    if !parser.consume_token(&Token::RParen) {
        let mut count = 0;
        loop {
            count += 1;
            if count > 64 {
                return Err(error());
            }
            parser.parse_identifier().map_err(|_| error())?;
            parser.parse_data_type().map_err(|_| error())?;
            if parser.consume_token(&Token::RParen) {
                break;
            }
            parser.expect_token(&Token::Comma).map_err(|_| error())?;
        }
    }
    parser
        .expect_keyword_is(Keyword::RETURNS)
        .map_err(|_| error())?;
    parser.parse_data_type().map_err(|_| error())?;
    for _ in 0..8 {
        if parser.parse_keyword(Keyword::DETERMINISTIC)
            || parser.parse_keywords(&[Keyword::NOT, Keyword::DETERMINISTIC])
            || parser.parse_keywords(&[Keyword::NO, Keyword::SQL])
            || parser.parse_keywords(&[Keyword::READS, Keyword::SQL, Keyword::DATA])
            || parser.parse_keywords(&[Keyword::CONTAINS, Keyword::SQL])
            || parser.parse_keywords(&[Keyword::SQL, Keyword::SECURITY, Keyword::INVOKER])
            || parser.parse_keywords(&[Keyword::SQL, Keyword::SECURITY, Keyword::DEFINER])
        {
            continue;
        }
        break;
    }
    let block = parser.parse_keyword(Keyword::BEGIN);
    parser
        .expect_keyword_is(Keyword::RETURN)
        .map_err(|_| error())?;
    let expression = parser.parse_expr().map_err(|_| error())?;
    let mut policy = StatementPolicy {
        writes: true,
        implicit_commit: true,
    };
    if expression.visit(&mut policy).is_break() {
        return Err(AppErrorDto::new(
            "database.unsupported_operation",
            "函数表达式包含不支持的操作",
        ));
    }
    if block {
        parser
            .expect_token(&Token::SemiColon)
            .map_err(|_| error())?;
        parser
            .expect_keyword_is(Keyword::END)
            .map_err(|_| error())?;
    }
    let _ = parser.consume_token(&Token::SemiColon);
    if parser.peek_token().token != Token::EOF {
        return Err(error());
    }
    if !allow_implicit_commit {
        return Err(AppErrorDto::new(
            "database.implicit_commit_confirmation",
            "创建函数可能隐式提交事务，请先确认",
        ));
    }
    Ok(Some(QueryPlan {
        text_protocol: vec![true],
        statements: vec![sql.trim().trim_end_matches(';').to_owned()],
        implicit_commit: true,
    }))
}

fn validate_sql(sql: &str, writes: bool, allow_implicit_commit: bool) -> AppResult<QueryPlan> {
    if sql.trim().is_empty() || sql.len() > 1024 * 1024 || sql.contains('\0') {
        return Err(invalid("sql", "SQL 应为 1 字节至 1 MiB，且不能包含空字符"));
    }
    // Bound the tokenizer's allocation too. This conservative raw separator
    // budget also counts literal/comment punctuation; it is a resource check,
    // never a read-only SQL classifier.
    if sql
        .chars()
        .filter(|character| !character.is_alphanumeric() && *character != '_')
        .take(8193)
        .count()
        > 8192
    {
        return Err(invalid("sql", "SQL 分隔符超过 8192 项资源预算，请缩小语句"));
    }
    // Conditional executable comments do not have source-preserving token
    // spans in this parser. Reject rather than interpreting server-version SQL.
    if sql.contains("/*!") {
        return Err(invalid("sql", "当前不支持 MySQL 条件执行注释"));
    }
    let tokens = Tokenizer::new(&MySqlDialect {}, sql)
        .tokenize_with_location()
        .map_err(|_| invalid("sql", "SQL 词法无法解析"))?;
    // A recursion limit alone does not bound left-associative AST chains.
    // Bound lexical shape BEFORE recursive parsing, visiting or dropping ASTs.
    if tokens.len() > 4096 {
        return Err(invalid("sql", "每次 SQL 最多 4096 个词法单元"));
    }
    let mut depth = 0usize;
    let mut operators = 0usize;
    for token in &tokens {
        match &token.token {
            Token::LParen => {
                depth += 1;
                if depth > 8 {
                    return Err(invalid("sql", "SQL 括号嵌套最多 8 层"));
                }
            }
            Token::RParen => depth = depth.saturating_sub(1),
            Token::SemiColon => operators = 0,
            Token::Whitespace(_)
            | Token::Comma
            | Token::Period
            | Token::EOF
            | Token::Number(..)
            | Token::SingleQuotedString(_)
            | Token::DoubleQuotedString(_)
            | Token::HexStringLiteral(_)
            | Token::NationalStringLiteral(_)
            | Token::SingleQuotedByteStringLiteral(_) => {}
            Token::Word(word)
                if word.quote_style.is_some() || word.keyword == Keyword::NoKeyword => {}
            Token::Word(word)
                if [
                    "SELECT",
                    "AS",
                    "FROM",
                    "WHERE",
                    "BY",
                    "ORDER",
                    "LIMIT",
                    "OFFSET",
                    "GROUP",
                    "HAVING",
                    "DISTINCT",
                    "ALL",
                    "ASC",
                    "DESC",
                    "WITH",
                    "RECURSIVE",
                    "ON",
                    "JOIN",
                    "LEFT",
                    "RIGHT",
                    "INNER",
                    "OUTER",
                    "CROSS",
                    "FULL",
                    "SHOW",
                    "TABLES",
                    "COLUMNS",
                    "DATABASES",
                    "SCHEMAS",
                    "NULL",
                    "TRUE",
                    "FALSE",
                ]
                .contains(&word.value.to_ascii_uppercase().as_str()) => {}
            // Include every other symbolic / keyword operator, including DIV,
            // COLLATE, arrows and future tokenizer variants. An allowlist of
            // operator spellings misses recursive AST chains.
            _ => operators += 1,
        }
        if operators > 64 {
            return Err(invalid("sql", "SQL 结构复杂度超过 64 项预算，请拆分查询"));
        }
    }
    if writes && let Some(plan) = mysql_function_sql(sql, &tokens, allow_implicit_commit)? {
        return Ok(plan);
    }
    let originals = original_statements(sql, &tokens)?;
    let statements = Parser::new(&MySqlDialect {})
        .with_recursion_limit(16)
        .with_tokens_with_locations(tokens)
        .parse_statements()
        .map_err(|_| invalid("sql", "SQL 语法无法解析，或解析深度超过 16 层"))?;
    if statements.is_empty() || statements.len() > 16 {
        return Err(invalid("sql", "每次允许 1—16 条只读语句"));
    }
    let mut policy = StatementPolicy {
        writes,
        implicit_commit: false,
    };
    if statements.visit(&mut policy).is_break() {
        return Err(AppErrorDto::new(
            "database.unsupported_operation",
            "不支持该 SQL；事务请使用会话工具栏，不允许会话设置、命名锁、文件 INTO 或管理命令",
        ));
    }
    if originals.len() != statements.len() {
        return Err(invalid("sql", "无法安全识别 SQL 语句边界"));
    }
    if policy.implicit_commit && !allow_implicit_commit {
        return Err(AppErrorDto::new(
            "database.implicit_commit_confirmation",
            "DDL 可能隐式提交已有事务且无法通过回滚撤销；请确认当前 SQL 后重新执行",
        ));
    }
    Ok(QueryPlan {
        text_protocol: statements
            .iter()
            .map(|statement| matches!(statement, Statement::DropFunction(_)))
            .collect(),
        statements: originals,
        implicit_commit: policy.implicit_commit,
    })
}

fn original_statements(
    sql: &str,
    tokens: &[sqlparser::tokenizer::TokenWithSpan],
) -> AppResult<Vec<String>> {
    let positions: Vec<_> = tokens
        .iter()
        .filter(|token| token.token == Token::SemiColon)
        .map(|token| (token.span.start.line, token.span.start.column))
        .collect();
    if positions.len() > 16 {
        return Err(invalid("sql", "每次允许 1—16 条只读语句"));
    }
    let mut separators = Vec::with_capacity(positions.len());
    let mut location = (1u64, 1u64);
    for (byte, character) in sql.char_indices() {
        if positions.get(separators.len()) == Some(&location) {
            separators.push(byte);
        }
        if character == '\n' {
            location.0 += 1;
            location.1 = 1;
        } else {
            location.1 += 1;
        }
    }
    if separators.len() != positions.len() {
        return Err(invalid("sql", "无法安全识别 SQL 语句边界"));
    }
    let mut start = 0;
    let mut separator = 0;
    let mut meaningful = false;
    let mut result = Vec::new();
    for token in tokens {
        match token.token {
            Token::SemiColon => {
                let end = separators[separator];
                separator += 1;
                if meaningful {
                    result.push(sql[start..end].trim().to_owned());
                }
                start = end + 1;
                meaningful = false;
            }
            Token::Whitespace(_) | Token::EOF => {}
            _ => meaningful = true,
        }
    }
    if meaningful {
        result.push(sql[start..].trim().to_owned());
    }
    if result.is_empty() || result.len() > 16 {
        return Err(invalid("sql", "每次允许 1—16 条只读语句"));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn database_object_functions_use_bounded_ddl_plans() {
        for sql in [
            "CREATE FUNCTION `db`.`f`() RETURNS INT DETERMINISTIC RETURN 1;",
            "CREATE FUNCTION f(a INT) RETURNS INT BEGIN RETURN a + 1; END;",
            "DROP FUNCTION `db`.`f`;",
        ] {
            let plan = plan_query(sql, true).expect("MySQL function DDL");
            assert_eq!(plan.statements.len(), 1);
            assert!(plan.implicit_commit);
            assert_eq!(plan.text_protocol, [true]);
            assert!(plan_query(sql, false).is_err());
        }
        for sql in [
            "CREATE FUNCTION f() RETURNS INT RETURN 1; DROP TABLE users;",
            "CREATE FUNCTION f RETURNS STRING SONAME 'evil.so';",
            "CREATE FUNCTION f() RETURNS INT RETURN GET_LOCK('x',1);",
        ] {
            assert!(plan_query(sql, true).is_err());
        }
        for sql in [
            "CREATE FUNCTION public.f() RETURNS integer LANGUAGE sql AS $$ SELECT 1; $$;",
            "CREATE FUNCTION public.f(a integer) RETURNS integer LANGUAGE plpgsql AS $$ BEGIN RETURN a + 1; END; $$;",
            "DROP FUNCTION public.f(integer);",
        ] {
            assert_eq!(
                postgres_plan_query(sql, true)
                    .expect("PostgreSQL function DDL")
                    .statements
                    .len(),
                1
            );
            assert!(postgres_plan_query(sql, false).is_err());
        }
        assert!(
            postgres_plan_query(
                "CREATE FUNCTION f() RETURNS integer LANGUAGE c AS 'evil.so', 'entry';",
                true
            )
            .is_err()
        );
    }

    #[test]
    fn managed_database_plans_complete_read_only_statements() {
        let values = plan("/* c */ WITH x AS (SELECT 1 v) SELECT * FROM x; SELECT 'a;b', NULL, 'O''Reilly'; SHOW TABLES").expect("read only");
        assert_eq!(values.len(), 3);
        let original = "/* 中文; 注释 */ SELECT 'a\\n;中' AS v; -- ; 注释\n SELECT 'O''Reilly'";
        assert_eq!(
            plan(original).expect("original boundaries"),
            vec![
                "/* 中文; 注释 */ SELECT 'a\\n;中' AS v",
                "-- ; 注释\n SELECT 'O''Reilly'"
            ]
        );
        assert!(values[1].contains("'a;b'"));
    }
    #[test]
    fn managed_database_rejects_writes_and_transaction_escape() {
        for sql in [
            "SELECT 1; COMMIT; DELETE FROM x",
            "WITH x AS (SELECT 1) UPDATE t SET v=1",
            "SELECT * FROM x FOR UPDATE",
            "SELECT 1 INTO @v",
            "SELECT 1 INTO OUTFILE '/tmp/x'",
            "CALL f()",
            "SET autocommit=1",
            "SELECT GET_LOCK('x',0)",
            "SELECT (SELECT RELEASE_ALL_LOCKS())",
            "/*!80000 DROP TABLE x */",
            "LOAD DATA LOCAL INFILE 'x' INTO TABLE t",
        ] {
            assert!(plan(sql).is_err(), "{sql}");
        }
    }
    #[test]
    fn managed_database_rejects_plan_boundaries() {
        assert!(plan("").is_err());
        assert!(plan(&format!("SELECT 1{}", " DIV 1".repeat(500))).is_err());
        assert!(plan(&format!("SELECT 'a'{}", " COLLATE utf8mb4_bin".repeat(500))).is_err());
        assert!(plan(&format!("SELECT 1{}", "+COALESCE(1,2)".repeat(500))).is_err());
        assert!(plan(&format!("SELECT {}1", "1+".repeat(500))).is_err());
        assert!(plan(&"SELECT 1;".repeat(17)).is_err());
        assert!(plan(&format!("SELECT {}1{}", "(".repeat(100), ")".repeat(100))).is_err());
        assert!(plan(&format!("SELECT '{}'", "x".repeat(1024 * 1024))).is_err());
    }
}
