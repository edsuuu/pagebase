//! Expressões, pela técnica de subida de precedência: um laço lê os operadores em cadeia e só chama a
//! si mesmo para o lado direito, que tem de amarrar mais forte.
//!
//! Dois contadores seguram o tamanho da árvore em `MAX_LEVELS`. `Parser::nesting` conta o que já está
//! aberto em volta (parênteses, lado direito de operador, argumento) e barra a recursão antes de ela
//! acontecer. O número que acompanha cada expressão pronta conta os níveis embaixo dela, e é ele que
//! barra `1+1+1+...`, que não aninha nada e mesmo assim gera uma árvore funda.

use super::{MAX_LEVELS, Parser, too_complex};
use crate::error::{Error, NOT_SUPPORTED, NUMBER_OUT_OF_RANGE, Result, UNDEFINED_FUNCTION};
use crate::sql::ast::{
    AggregateFunction, Arithmetic, BinaryOperator, Comparison, Expression, Function,
};
use crate::sql::lexer::TokenKind;
use crate::value::Value;

// Da que amarra mais fraco para a que amarra mais forte, como no PostgreSQL.
const LOWEST: u8 = 0;
const OR: u8 = 1;
const AND: u8 = 2;
const NOT: u8 = 3;
const IS: u8 = 4;
const COMPARISON: u8 = 5;
const MEMBERSHIP: u8 = 6;
const CONCATENATION: u8 = 7;
const SUM: u8 = 8;
const PRODUCT: u8 = 9;
const SIGN: u8 = 10;

struct Parsed {
    expression: Expression,
    levels: usize,
}

impl Parsed {
    fn leaf(expression: Expression) -> Parsed {
        Parsed {
            expression,
            levels: 1,
        }
    }

    /// Põe um nó em cima de filhos cujo mais fundo tem `levels` níveis.
    fn above(levels: usize, expression: Expression) -> Result<Parsed> {
        if levels == MAX_LEVELS {
            return Err(too_complex());
        }
        Ok(Parsed {
            expression,
            levels: levels + 1,
        })
    }

    fn negated_if(self, is_negated: bool) -> Result<Parsed> {
        if !is_negated {
            return Ok(self);
        }
        Parsed::above(self.levels, Expression::Not(Box::new(self.expression)))
    }
}

impl Parser<'_> {
    pub(super) fn expression(&mut self) -> Result<Expression> {
        Ok(self.operators(LOWEST)?.expression)
    }

    /// Lê uma expressão que está dentro de outra.
    fn nested(&mut self, minimum: u8) -> Result<Parsed> {
        if self.nesting == MAX_LEVELS {
            return Err(too_complex());
        }
        self.nesting += 1;
        let parsed = self.operators(minimum)?;
        self.nesting -= 1;
        Ok(parsed)
    }

    /// Lê um operando e todos os operadores seguintes de precedência `minimum` ou maior.
    fn operators(&mut self, minimum: u8) -> Result<Parsed> {
        let mut left = self.prefix(minimum)?;
        // `a < b < c` e `a LIKE b LIKE c` não têm leitura certa: o PostgreSQL recusa, e aqui também.
        let mut forbidden = None;
        loop {
            if let Some((operator, precedence)) = self.peek_operator() {
                if precedence < minimum {
                    return Ok(left);
                }
                if forbidden == Some(precedence) {
                    return Err(self.unexpected("parênteses em volta da primeira comparação"));
                }
                self.position += 1;
                let right = self.nested(precedence + 1)?;
                forbidden = matches!(operator, BinaryOperator::Compare(_)).then_some(precedence);
                left = binary(operator, left, right)?;
                continue;
            }
            if minimum <= IS && self.accept_word("is") {
                let is_negated = self.accept_word("not");
                self.expect_word("null")?;
                left = Parsed::above(left.levels, Expression::IsNull(Box::new(left.expression)))?
                    .negated_if(is_negated)?;
                forbidden = None;
                continue;
            }
            if minimum <= MEMBERSHIP && self.is_membership() {
                if forbidden == Some(MEMBERSHIP) {
                    return Err(self.unexpected("parênteses em volta da primeira comparação"));
                }
                let is_list = self.is_word_at(self.position, "in")
                    || self.is_word_at(self.position + 1, "in");
                forbidden = (!is_list).then_some(MEMBERSHIP);
                left = self.membership(left)?;
                continue;
            }
            return Ok(left);
        }
    }

    fn peek_operator(&self) -> Option<(BinaryOperator, u8)> {
        let compare = |comparison| (BinaryOperator::Compare(comparison), COMPARISON);
        let calculate =
            |arithmetic, precedence| (BinaryOperator::Arithmetic(arithmetic), precedence);
        match self.peek()? {
            TokenKind::Word(word) if word == "or" => Some((BinaryOperator::Or, OR)),
            TokenKind::Word(word) if word == "and" => Some((BinaryOperator::And, AND)),
            TokenKind::Symbol(symbol) => match *symbol {
                "=" => Some(compare(Comparison::Equal)),
                "<>" | "!=" => Some(compare(Comparison::NotEqual)),
                "<" => Some(compare(Comparison::Less)),
                "<=" => Some(compare(Comparison::LessOrEqual)),
                ">" => Some(compare(Comparison::Greater)),
                ">=" => Some(compare(Comparison::GreaterOrEqual)),
                "||" => Some((BinaryOperator::Concatenate, CONCATENATION)),
                "+" => Some(calculate(Arithmetic::Add, SUM)),
                "-" => Some(calculate(Arithmetic::Subtract, SUM)),
                "*" => Some(calculate(Arithmetic::Multiply, PRODUCT)),
                "/" => Some(calculate(Arithmetic::Divide, PRODUCT)),
                "%" => Some(calculate(Arithmetic::Remainder, PRODUCT)),
                _ => None,
            },
            _ => None,
        }
    }

    /// Se o que vem é `[NOT] IN`, `[NOT] LIKE` ou `[NOT] BETWEEN`.
    fn is_membership(&self) -> bool {
        let position = self.position + usize::from(self.is_word_at(self.position, "not"));
        ["in", "like", "between"]
            .iter()
            .any(|word| self.is_word_at(position, word))
    }

    fn membership(&mut self, operand: Parsed) -> Result<Parsed> {
        let is_negated = self.accept_word("not");
        if self.accept_word("like") {
            let pattern = self.nested(MEMBERSHIP + 1)?;
            return binary(BinaryOperator::Like, operand, pattern)?.negated_if(is_negated);
        }
        if self.accept_word("between") {
            let low = self.nested(MEMBERSHIP + 1)?;
            self.expect_word("and")?;
            let high = self.nested(MEMBERSHIP + 1)?;
            let levels = operand.levels.max(low.levels).max(high.levels);
            let between = Expression::Between {
                operand: Box::new(operand.expression),
                low: Box::new(low.expression),
                high: Box::new(high.expression),
            };
            return Parsed::above(levels, between)?.negated_if(is_negated);
        }
        self.expect_word("in")?;
        let (list, levels) = self.expression_list()?;
        let membership = Expression::In {
            operand: Box::new(operand.expression),
            list,
        };
        Parsed::above(operand.levels.max(levels), membership)?.negated_if(is_negated)
    }

    /// Lista entre parênteses e os níveis do item mais fundo.
    fn expression_list(&mut self) -> Result<(Vec<Expression>, usize)> {
        let mut levels = 0;
        let list = self.parenthesized(|parser| {
            let item = parser.nested(LOWEST)?;
            levels = levels.max(item.levels);
            Ok(item.expression)
        })?;
        Ok((list, levels))
    }

    fn prefix(&mut self, minimum: u8) -> Result<Parsed> {
        if minimum <= NOT && self.accept_word("not") {
            return self.nested(NOT)?.negated_if(true);
        }
        if !self.accept_symbol("-") {
            return self.primary("");
        }
        if matches!(
            self.peek(),
            Some(TokenKind::Integer(_) | TokenKind::Decimal(_))
        ) {
            return self.primary("-");
        }
        let operand = self.nested(SIGN)?;
        Parsed::above(
            operand.levels,
            Expression::Negate(Box::new(operand.expression)),
        )
    }

    /// `sign` entra no número antes da conversão: `-9223372036854775808` cabe e o oposto dele não.
    fn primary(&mut self, sign: &str) -> Result<Parsed> {
        let literal = match self.peek() {
            Some(TokenKind::Text(text)) => Value::Text(text.clone()),
            Some(TokenKind::Integer(digits)) => {
                let number = format!("{sign}{digits}");
                Value::Integer(number.parse().map_err(|_| {
                    Error::new(
                        NUMBER_OUT_OF_RANGE,
                        format!("{number} não cabe em INTEGER de 64 bits"),
                    )
                })?)
            }
            Some(TokenKind::Decimal(digits)) => {
                let number = format!("{sign}{digits}");
                let real = number.parse().ok().filter(|real: &f64| real.is_finite());
                Value::Real(real.ok_or_else(|| {
                    Error::new(NUMBER_OUT_OF_RANGE, format!("{number} não cabe em REAL"))
                })?)
            }
            Some(TokenKind::Word(word)) if word == "null" => Value::Null,
            Some(TokenKind::Word(word)) if word == "true" => Value::Boolean(true),
            Some(TokenKind::Word(word)) if word == "false" => Value::Boolean(false),
            Some(TokenKind::Symbol("(")) => {
                self.position += 1;
                let parsed = self.nested(LOWEST)?;
                self.expect_symbol(")")?;
                return Ok(parsed);
            }
            _ => return self.name(),
        };
        self.position += 1;
        Ok(Parsed::leaf(Expression::Literal(literal)))
    }

    /// Coluna, coluna com a tabela na frente ou chamada de função.
    fn name(&mut self) -> Result<Parsed> {
        let Some(name) = self.accept_identifier() else {
            return Err(self.unexpected("uma expressão"));
        };
        if self.peek() == Some(&TokenKind::Symbol("(")) {
            return self.call(&name);
        }
        if !self.accept_symbol(".") {
            return Ok(Parsed::leaf(Expression::Column { table: None, name }));
        }
        Ok(Parsed::leaf(Expression::Column {
            table: Some(name),
            name: self.identifier()?,
        }))
    }

    fn call(&mut self, name: &str) -> Result<Parsed> {
        let aggregate = match name {
            "count" => Some(AggregateFunction::Count),
            "sum" => Some(AggregateFunction::Sum),
            "avg" => Some(AggregateFunction::Average),
            "min" => Some(AggregateFunction::Minimum),
            "max" => Some(AggregateFunction::Maximum),
            _ => None,
        };
        if let Some(function) = aggregate {
            return self.aggregate(function);
        }
        let function = match name {
            "coalesce" => Function::Coalesce,
            "length" => Function::Length,
            "abs" => Function::Absolute,
            _ => {
                return Err(Error::new(
                    UNDEFINED_FUNCTION,
                    format!("a função {name} não existe"),
                ));
            }
        };
        let (arguments, levels) = self.expression_list()?;
        Parsed::above(
            levels,
            Expression::Call {
                function,
                arguments,
            },
        )
    }

    fn aggregate(&mut self, function: AggregateFunction) -> Result<Parsed> {
        self.expect_symbol("(")?;
        if function == AggregateFunction::Count && self.accept_symbol("*") {
            self.expect_symbol(")")?;
            return Ok(Parsed::leaf(Expression::Aggregate {
                function,
                argument: None,
            }));
        }
        if self.accept_word("distinct") {
            return Err(Error::new(
                NOT_SUPPORTED,
                "DISTINCT dentro de função de agregação não é aceito",
            ));
        }
        let argument = self.nested(LOWEST)?;
        self.expect_symbol(")")?;
        Parsed::above(
            argument.levels,
            Expression::Aggregate {
                function,
                argument: Some(Box::new(argument.expression)),
            },
        )
    }
}

fn binary(operator: BinaryOperator, left: Parsed, right: Parsed) -> Result<Parsed> {
    Parsed::above(
        left.levels.max(right.levels),
        Expression::Binary {
            operator,
            left: Box::new(left.expression),
            right: Box::new(right.expression),
        },
    )
}
