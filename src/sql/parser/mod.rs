//! Descida recursiva escrita à mão: uma função por construção da gramática.
//!
//! Reconhece a gramática inteira da v1. O resto é erro de sintaxe (`42601`) ou recurso não aceito
//! (`0A000`), nunca um resultado diferente do pedido. Este arquivo tem as instruções e as ferramentas
//! de leitura; `expression` tem as expressões; `select`, a consulta.

mod expression;
mod select;

use super::ast::{ColumnDefinition, Expression, Statement};
use super::lexer::{Token, TokenKind, tokenize};
use crate::error::{Error, NOT_SUPPORTED, Result, SYNTAX_ERROR, TOO_COMPLEX};
use crate::value::Type;

/// Níveis de uma árvore de expressão, parênteses um dentro do outro e tabelas em um `FROM`. Protege a
/// pilha de quem analisa, planeja, avalia e libera a árvore.
const MAX_LEVELS: usize = 200;

/// Palavras que não servem de nome. Sem elas, `FROM t WHERE` leria `where` como apelido de `t`, e
/// `SELECT a ISNULL` daria o valor de `a` no lugar do teste de nulo.
const RESERVED_WORDS: [&str; 58] = [
    "all",
    "and",
    "as",
    "asc",
    "case",
    "cast",
    "check",
    "collate",
    "column",
    "constraint",
    "create",
    "cross",
    "default",
    "desc",
    "distinct",
    "else",
    "end",
    "except",
    "false",
    "fetch",
    "for",
    "foreign",
    "from",
    "full",
    "group",
    "having",
    "in",
    "inner",
    "intersect",
    "into",
    "is",
    "isnull",
    "join",
    "left",
    "like",
    "limit",
    "natural",
    "not",
    "notnull",
    "null",
    "offset",
    "on",
    "or",
    "order",
    "outer",
    "primary",
    "references",
    "right",
    "select",
    "table",
    "then",
    "true",
    "union",
    "unique",
    "using",
    "when",
    "where",
    "with",
];

/// As instruções do texto, na ordem. Uma instrução que cita `pg_catalog` vira `SystemCatalog` sem ser
/// analisada, porque o `psql` usa nela sintaxe que este banco não lê, e encerra a lista: executá-la é
/// sempre um erro, e um erro descarta o resto da mensagem.
pub fn parse(sql: &str) -> Result<Vec<Statement>> {
    let (tokens, mut lexer_error) = tokenize(sql);
    let mut statements = Vec::new();
    let mut pieces = tokens
        .split(|token| token.kind == TokenKind::Symbol(";"))
        .peekable();
    while let Some(piece) = pieces.next() {
        if piece
            .iter()
            .any(|token| matches!(&token.kind, TokenKind::Word(word) if word == "pg_catalog"))
        {
            statements.push(Statement::SystemCatalog);
            return Ok(statements);
        }
        if pieces.peek().is_none()
            && let Some(error) = lexer_error.take()
        {
            return Err(error);
        }
        if piece.is_empty() {
            continue;
        }
        let mut parser = Parser {
            sql,
            tokens: piece,
            position: 0,
            nesting: 0,
        };
        statements.push(parser.statement()?);
        if parser.position < piece.len() {
            return Err(parser.unexpected("o fim da instrução"));
        }
    }
    Ok(statements)
}

/// Lê uma instrução.
struct Parser<'a> {
    sql: &'a str,
    tokens: &'a [Token],
    position: usize,
    /// Quantas expressões estão abertas em volta da que está sendo lida.
    nesting: usize,
}

impl Parser<'_> {
    fn statement(&mut self) -> Result<Statement> {
        let Some(TokenKind::Word(word)) = self.peek().cloned() else {
            return Err(self.unexpected("uma instrução"));
        };
        self.position += 1;
        match word.as_str() {
            "create" => self.create(),
            "drop" => self.drop_object(),
            "insert" => self.insert(),
            "update" => self.update(),
            "delete" => self.delete(),
            "select" => Ok(Statement::Select(Box::new(self.select()?))),
            "explain" => {
                self.expect_word("select")?;
                Ok(Statement::Explain(Box::new(self.select()?)))
            }
            "start" => {
                self.expect_word("transaction")?;
                Ok(Statement::Begin)
            }
            "begin" => Ok(self.transaction_command(Statement::Begin)),
            "commit" | "end" => Ok(self.transaction_command(Statement::Commit)),
            "rollback" => Ok(self.transaction_command(Statement::Rollback)),
            _ => {
                self.position -= 1;
                Err(Error::new(
                    NOT_SUPPORTED,
                    format!("instrução não aceita, perto de {}", self.near()),
                ))
            }
        }
    }

    fn transaction_command(&mut self, statement: Statement) -> Statement {
        let _ = self.accept_word("transaction") || self.accept_word("work");
        statement
    }

    fn create(&mut self) -> Result<Statement> {
        if self.accept_word("table") {
            return self.create_table();
        }
        let is_unique = self.accept_word("unique");
        self.expect_word("index")?;
        let if_not_exists = self.accept_if_not_exists()?;
        let name = self.identifier()?;
        self.expect_word("on")?;
        Ok(Statement::CreateIndex {
            name,
            table: self.identifier()?,
            columns: self.parenthesized(Parser::identifier)?,
            is_unique,
            if_not_exists,
            sql: self.text_so_far(),
        })
    }

    fn create_table(&mut self) -> Result<Statement> {
        Ok(Statement::CreateTable {
            if_not_exists: self.accept_if_not_exists()?,
            name: self.identifier()?,
            columns: self.parenthesized(Parser::column_definition)?,
            sql: self.text_so_far(),
        })
    }

    fn column_definition(&mut self) -> Result<ColumnDefinition> {
        let mut column = ColumnDefinition {
            name: self.identifier()?,
            column_type: self.type_name()?,
            is_primary_key: false,
            is_not_null: false,
            is_unique: false,
        };
        loop {
            if self.accept_word("primary") {
                self.expect_word("key")?;
                column.is_primary_key = true;
                column.is_not_null = true;
            } else if self.accept_word("not") {
                self.expect_word("null")?;
                column.is_not_null = true;
            } else if self.accept_word("unique") {
                column.is_unique = true;
            } else {
                return Ok(column);
            }
        }
    }

    fn type_name(&mut self) -> Result<Type> {
        let name = self.identifier()?;
        match name.as_str() {
            "boolean" | "bool" => Ok(Type::Boolean),
            "integer" | "int" | "bigint" => Ok(Type::Integer),
            "real" | "float" => Ok(Type::Real),
            "double" => {
                self.expect_word("precision")?;
                Ok(Type::Real)
            }
            "text" | "varchar" => Ok(Type::Text),
            _ => Err(Error::new(
                NOT_SUPPORTED,
                format!("tipo não aceito: {name}"),
            )),
        }
    }

    fn drop_object(&mut self) -> Result<Statement> {
        let is_table = self.accept_word("table");
        if !is_table {
            self.expect_word("index")?;
        }
        let if_exists = self.accept_word("if");
        if if_exists {
            self.expect_word("exists")?;
        }
        let name = self.identifier()?;
        if is_table {
            return Ok(Statement::DropTable { name, if_exists });
        }
        Ok(Statement::DropIndex { name, if_exists })
    }

    fn insert(&mut self) -> Result<Statement> {
        self.expect_word("into")?;
        let table = self.identifier()?;
        let columns = match self.peek() {
            Some(TokenKind::Symbol("(")) => Some(self.parenthesized(Parser::identifier)?),
            _ => None,
        };
        self.expect_word("values")?;
        let rows = self.list(|parser| parser.parenthesized(Parser::expression))?;
        Ok(Statement::Insert {
            table,
            columns,
            rows,
        })
    }

    fn update(&mut self) -> Result<Statement> {
        let table = self.identifier()?;
        self.expect_word("set")?;
        let assignments = self.list(|parser| {
            let column = parser.identifier()?;
            parser.expect_symbol("=")?;
            Ok((column, parser.expression()?))
        })?;
        Ok(Statement::Update {
            table,
            assignments,
            filter: self.optional_filter()?,
        })
    }

    fn delete(&mut self) -> Result<Statement> {
        self.expect_word("from")?;
        Ok(Statement::Delete {
            table: self.identifier()?,
            filter: self.optional_filter()?,
        })
    }

    fn optional_filter(&mut self) -> Result<Option<Expression>> {
        if !self.accept_word("where") {
            return Ok(None);
        }
        self.expression().map(Some)
    }

    fn accept_if_not_exists(&mut self) -> Result<bool> {
        if !self.accept_word("if") {
            return Ok(false);
        }
        self.expect_word("not")?;
        self.expect_word("exists")?;
        Ok(true)
    }

    /// Um ou mais itens separados por vírgula.
    fn list<T>(&mut self, mut item: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let mut items = vec![item(self)?];
        while self.accept_symbol(",") {
            items.push(item(self)?);
        }
        Ok(items)
    }

    fn parenthesized<T>(&mut self, item: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        self.expect_symbol("(")?;
        let items = self.list(item)?;
        self.expect_symbol(")")?;
        Ok(items)
    }

    fn peek(&self) -> Option<&TokenKind> {
        self.tokens.get(self.position).map(|token| &token.kind)
    }

    fn is_word_at(&self, position: usize, word: &str) -> bool {
        matches!(self.tokens.get(position), Some(Token { kind: TokenKind::Word(found), .. }) if found == word)
    }

    fn accept_symbol(&mut self, symbol: &str) -> bool {
        let is_match = matches!(self.peek(), Some(TokenKind::Symbol(found)) if *found == symbol);
        self.position += usize::from(is_match);
        is_match
    }

    fn accept_word(&mut self, word: &str) -> bool {
        let is_match = self.is_word_at(self.position, word);
        self.position += usize::from(is_match);
        is_match
    }

    fn expect_symbol(&mut self, symbol: &str) -> Result<()> {
        if self.accept_symbol(symbol) {
            return Ok(());
        }
        Err(self.unexpected(&format!("\"{symbol}\"")))
    }

    fn expect_word(&mut self, word: &str) -> Result<()> {
        if self.accept_word(word) {
            return Ok(());
        }
        Err(self.unexpected(&word.to_uppercase()))
    }

    fn accept_identifier(&mut self) -> Option<String> {
        let Some(TokenKind::Word(name)) = self.peek() else {
            return None;
        };
        if RESERVED_WORDS.contains(&name.as_str()) {
            return None;
        }
        let name = name.clone();
        self.position += 1;
        Some(name)
    }

    fn identifier(&mut self) -> Result<String> {
        self.accept_identifier()
            .ok_or_else(|| self.unexpected("um nome"))
    }

    /// Texto da instrução, do começo até o último pedaço lido.
    fn text_so_far(&self) -> String {
        let start = self.tokens[0].span.start;
        let end = self.tokens[self.position - 1].span.end;
        self.sql[start..end].to_owned()
    }

    fn unexpected(&self, wanted: &str) -> Error {
        if self.near().starts_with("\"\"") {
            return Error::new(NOT_SUPPORTED, "nome entre aspas duplas não é aceito");
        }
        Error::new(
            SYNTAX_ERROR,
            format!(
                "erro de sintaxe: esperado {wanted}, perto de {}",
                self.near()
            ),
        )
    }

    fn near(&self) -> String {
        match self.tokens.get(self.position) {
            Some(token) => format!("\"{}\"", &self.sql[token.span.clone()]),
            None => "fim da instrução".to_owned(),
        }
    }
}

fn too_complex() -> Error {
    Error::new(
        TOO_COMPLEX,
        format!(
            "a instrução passa de {MAX_LEVELS} níveis, contando operadores em cadeia; para lista longa use IN (...)"
        ),
    )
}
