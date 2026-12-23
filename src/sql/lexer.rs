//! Corta o texto SQL em palavras, números, literais de texto e símbolos. Espaço e comentário somem.
//!
//! Palavra sai com A a Z em minúsculas e o resto como foi escrito, igual ao PostgreSQL em UTF-8. Assim
//! ela volta a ser a mesma palavra quando o catálogo a lê de novo: a minúscula de `İ` são dois
//! caracteres, e o segundo não cabe em nome.
//!
//! Número sai como foi escrito: o sinal é do analisador, porque
//! `-9223372036854775808` cabe em 64 bits e `9223372036854775808` não.

use std::ops::Range;

use crate::error::{Error, Result, SYNTAX_ERROR};

/// Os de dois caracteres vêm antes, para `<=` não virar `<` e `=`.
const SYMBOLS: [&str; 18] = [
    "<=", ">=", "<>", "!=", "||", "(", ")", ",", ";", ".", "*", "+", "-", "/", "%", "=", "<", ">",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Word(String),
    Integer(String),
    Decimal(String),
    Text(String),
    Symbol(&'static str),
    /// Nome entre aspas duplas, número colado em letra ou caractere fora da gramática. Quem recusa é
    /// o analisador.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Range<usize>,
}

/// Os pedaços lidos até o fim ou até o primeiro erro, e o erro. Só há erro quando um literal, um
/// comentário ou um nome não fecha, ou seja, quando ainda falta texto.
pub fn tokenize(sql: &str) -> (Vec<Token>, Option<Error>) {
    let mut tokens = Vec::new();
    let mut position = 0;
    loop {
        match next_token(sql, position) {
            Ok(Some(token)) => {
                position = token.span.end;
                tokens.push(token);
            }
            Ok(None) => return (tokens, None),
            Err(error) => return (tokens, Some(error)),
        }
    }
}

fn next_token(sql: &str, position: usize) -> Result<Option<Token>> {
    let start = skip_blanks(sql, position)?;
    let rest = &sql[start..];
    let Some(first) = rest.chars().next() else {
        return Ok(None);
    };
    let (kind, length) = if first.is_alphabetic() || first == '_' {
        let length = prefix_length(rest, is_word_character);
        (TokenKind::Word(rest[..length].to_ascii_lowercase()), length)
    } else if first.is_ascii_digit() || (first == '.' && starts_with_digit(&rest[1..])) {
        read_number(rest)
    } else if first == '\'' {
        read_text(rest)?
    } else if let Some(symbol) = SYMBOLS.iter().find(|symbol| rest.starts_with(**symbol)) {
        (TokenKind::Symbol(symbol), symbol.len())
    } else if first == '"' {
        let closing = rest[1..]
            .find('"')
            .ok_or_else(|| Error::new(SYNTAX_ERROR, "nome sem as aspas finais"))?;
        (TokenKind::Unknown, closing + 2)
    } else {
        (TokenKind::Unknown, first.len_utf8())
    };
    Ok(Some(Token {
        kind,
        span: start..start + length,
    }))
}

/// Posição do próximo caractere que não é espaço nem comentário.
fn skip_blanks(sql: &str, mut position: usize) -> Result<usize> {
    loop {
        let rest = &sql[position..];
        let length = if rest.starts_with("--") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            comment_length(rest)?
        } else {
            prefix_length(rest, |character| character.is_ascii_whitespace())
        };
        if length == 0 {
            return Ok(position);
        }
        position += length;
    }
}

/// Se `sql` só tem espaço e comentário, sem nenhuma instrução.
pub fn is_blank(sql: &str) -> bool {
    skip_blanks(sql, 0).is_ok_and(|position| position == sql.len())
}

/// Um comentário pode ter outros dentro, como no PostgreSQL.
fn comment_length(rest: &str) -> Result<usize> {
    let bytes = rest.as_bytes();
    let mut open = 0;
    let mut index = 0;
    while index + 1 < bytes.len() {
        match &bytes[index..index + 2] {
            b"/*" => open += 1,
            b"*/" => open -= 1,
            _ => {
                index += 1;
                continue;
            }
        }
        index += 2;
        if open == 0 {
            return Ok(index);
        }
    }
    Err(Error::new(SYNTAX_ERROR, "comentário sem o */ final"))
}

fn is_word_character(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

fn starts_with_digit(text: &str) -> bool {
    text.starts_with(|character: char| character.is_ascii_digit())
}

fn prefix_length(text: &str, belongs: impl Fn(char) -> bool) -> usize {
    text.find(|character| !belongs(character))
        .unwrap_or(text.len())
}

/// Onde termina cada instrução completa de `sql`: depois de cada `;` fora de literal e de comentário.
pub fn statement_ends(sql: &str) -> Vec<usize> {
    let (tokens, _) = tokenize(sql);
    tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Symbol(";"))
        .map(|token| token.span.end)
        .collect()
}

fn read_number(rest: &str) -> (TokenKind, usize) {
    let digits_length = |text: &str| prefix_length(text, |character| character.is_ascii_digit());
    let integer_length = digits_length(rest);
    let mut length = integer_length;
    if rest[length..].starts_with('.') {
        length += 1;
        length += digits_length(&rest[length..]);
    }
    if let Some(exponent) = rest[length..].strip_prefix(['e', 'E']) {
        let unsigned = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if starts_with_digit(unsigned) {
            length = rest.len() - unsigned.len() + digits_length(unsigned);
        }
    }
    if rest[length..].starts_with(is_word_character) {
        let glued = prefix_length(&rest[length..], is_word_character);
        return (TokenKind::Unknown, length + glued);
    }
    let number = rest[..length].to_owned();
    if length == integer_length {
        return (TokenKind::Integer(number), length);
    }
    (TokenKind::Decimal(number), length)
}

fn read_text(rest: &str) -> Result<(TokenKind, usize)> {
    let mut text = String::new();
    let mut characters = rest.char_indices().skip(1).peekable();
    while let Some((index, character)) = characters.next() {
        if character != '\'' {
            text.push(character);
            continue;
        }
        if characters.next_if(|(_, next)| *next == '\'').is_none() {
            return Ok((TokenKind::Text(text), index + 1));
        }
        text.push('\'');
    }
    Err(Error::new(SYNTAX_ERROR, "texto sem a aspa final"))
}
