//! A consulta: `SELECT` e suas cláusulas.

use super::{MAX_LEVELS, Parser, too_complex};
use crate::error::Result;
use crate::sql::ast::{Expression, From, Join, OrderItem, Select, SelectItem, TableReference};
use crate::sql::lexer::TokenKind;

impl Parser<'_> {
    /// Tudo o que vem depois da palavra `SELECT`.
    pub(super) fn select(&mut self) -> Result<Select> {
        let mut select = Select {
            is_distinct: self.accept_word("distinct"),
            items: self.list(Parser::select_item)?,
            from: None,
            filter: None,
            group_by: Vec::new(),
            having: None,
            order_by: Vec::new(),
            limit: None,
            offset: None,
        };
        if self.accept_word("from") {
            select.from = Some(self.from()?);
        }
        select.filter = self.optional_filter()?;
        if self.accept_word("group") {
            self.expect_word("by")?;
            select.group_by = self.list(Parser::expression)?;
        }
        if self.accept_word("having") {
            select.having = Some(self.expression()?);
        }
        if self.accept_word("order") {
            self.expect_word("by")?;
            select.order_by = self.list(Parser::order_item)?;
        }
        loop {
            if select.limit.is_none() && self.accept_word("limit") {
                select.limit = Some(self.expression()?);
            } else if select.offset.is_none() && self.accept_word("offset") {
                select.offset = Some(self.expression()?);
            } else {
                return Ok(select);
            }
        }
    }

    fn select_item(&mut self) -> Result<SelectItem> {
        if self.accept_symbol("*") {
            return Ok(SelectItem::Everything(None));
        }
        let following = self.tokens[self.position..].get(..3);
        if let Some([table, dot, star]) = following
            && let TokenKind::Word(table) = &table.kind
            && dot.kind == TokenKind::Symbol(".")
            && star.kind == TokenKind::Symbol("*")
        {
            let table = table.clone();
            self.position += 3;
            return Ok(SelectItem::Everything(Some(table)));
        }
        Ok(SelectItem::Expression {
            expression: self.expression()?,
            alias: self.alias()?,
        })
    }

    fn alias(&mut self) -> Result<Option<String>> {
        if self.accept_word("as") {
            return self.identifier().map(Some);
        }
        Ok(self.accept_identifier())
    }

    fn from(&mut self) -> Result<From> {
        let table = self.table_reference()?;
        let mut joins = Vec::new();
        loop {
            let is_left = self.accept_word("left");
            if is_left {
                self.accept_word("outer");
                self.expect_word("join")?;
            } else if self.accept_word("inner") {
                self.expect_word("join")?;
            } else if !self.accept_word("join") {
                return Ok(From { table, joins });
            }
            // Cada junção é um nível a mais em cima da primeira tabela.
            if joins.len() + 1 == MAX_LEVELS {
                return Err(too_complex());
            }
            let table = self.table_reference()?;
            self.expect_word("on")?;
            joins.push(Join {
                is_left,
                table,
                condition: self.expression()?,
            });
        }
    }

    fn table_reference(&mut self) -> Result<TableReference> {
        Ok(TableReference {
            name: self.identifier()?,
            alias: self.alias()?,
        })
    }

    fn order_item(&mut self) -> Result<OrderItem> {
        let expression: Expression = self.expression()?;
        let is_descending = self.accept_word("desc");
        if !is_descending {
            self.accept_word("asc");
        }
        Ok(OrderItem {
            expression,
            is_descending,
        })
    }
}
