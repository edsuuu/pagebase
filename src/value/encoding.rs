//! Linha e chave em bytes.
//!
//! Linha: para cada valor, um byte de marca (0 `NULL`, 1 inteiro, 2 texto, 3 real, 4 booleano) e o
//! conteúdo. Números em 8 bytes little-endian; texto em UTF-8 com o tamanho em 4 bytes na frente;
//! booleano em 1 byte.
//!
//! Chave: comparar os bytes dá o mesmo que comparar os valores, da primeira coluna para a última, com
//! `NULL` depois de tudo. Vale entre chaves com os mesmos tipos nas mesmas posições. Nenhum valor é
//! começo de outro, então uma coluna nunca invade a comparação da seguinte. Não há decodificação: o
//! índice leva à linha, e o valor é lido de lá.

use super::Value;
use crate::error::{DATA_CORRUPTED, Error, Result};

const NULL_TAG: u8 = 0;
const INTEGER_TAG: u8 = 1;
const TEXT_TAG: u8 = 2;
const REAL_TAG: u8 = 3;
const BOOLEAN_TAG: u8 = 4;

const KEY_VALUE_TAG: u8 = 1;
const KEY_NULL_TAG: u8 = 2;
/// Zero dentro do texto vira zero e este byte; zero e zero termina o texto.
const KEY_ESCAPE: u8 = 0xFF;

const SIGN_BIT: u64 = 1 << 63;

pub fn encode_row(values: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in values {
        match value {
            Value::Null => bytes.push(NULL_TAG),
            Value::Boolean(boolean) => bytes.extend([BOOLEAN_TAG, u8::from(*boolean)]),
            Value::Integer(number) => {
                bytes.push(INTEGER_TAG);
                bytes.extend_from_slice(&number.to_le_bytes());
            }
            Value::Real(number) => {
                bytes.push(REAL_TAG);
                bytes.extend_from_slice(&number.to_le_bytes());
            }
            Value::Text(text) => {
                bytes.push(TEXT_TAG);
                bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
                bytes.extend_from_slice(text.as_bytes());
            }
        }
    }
    bytes
}

pub fn decode_row(bytes: &[u8]) -> Result<Vec<Value>> {
    let mut values = Vec::new();
    let mut remaining = bytes;
    while !remaining.is_empty() {
        let (value, rest) = decode_value(remaining)
            .ok_or_else(|| Error::new(DATA_CORRUPTED, "linha gravada com bytes inválidos"))?;
        values.push(value);
        remaining = rest;
    }
    Ok(values)
}

fn decode_value(bytes: &[u8]) -> Option<(Value, &[u8])> {
    let (tag, bytes) = bytes.split_first()?;
    match *tag {
        NULL_TAG => Some((Value::Null, bytes)),
        BOOLEAN_TAG => {
            let (byte, rest) = bytes.split_first()?;
            (*byte <= 1).then_some((Value::Boolean(*byte == 1), rest))
        }
        INTEGER_TAG => {
            let (number, rest) = bytes.split_first_chunk()?;
            Some((Value::Integer(i64::from_le_bytes(*number)), rest))
        }
        REAL_TAG => {
            let (number, rest) = bytes.split_first_chunk()?;
            let number = f64::from_le_bytes(*number);
            number.is_finite().then_some((Value::Real(number), rest))
        }
        TEXT_TAG => {
            let (length, rest) = bytes.split_first_chunk()?;
            let (text, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
            let text = str::from_utf8(text).ok()?;
            Some((Value::Text(text.to_owned()), rest))
        }
        _ => None,
    }
}

pub fn encode_key(values: &[Value]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in values {
        let is_null = *value == Value::Null;
        bytes.push(if is_null { KEY_NULL_TAG } else { KEY_VALUE_TAG });
        match value {
            Value::Null => {}
            Value::Boolean(boolean) => bytes.push(u8::from(*boolean)),
            Value::Integer(number) => bytes.extend_from_slice(&encode_row_id(*number)),
            Value::Real(number) => bytes.extend_from_slice(&encode_real(*number)),
            Value::Text(text) => {
                for byte in text.bytes() {
                    bytes.push(byte);
                    if byte == 0 {
                        bytes.push(KEY_ESCAPE);
                    }
                }
                bytes.extend([0, 0]);
            }
        }
    }
    bytes
}

/// A menor chave que vem depois de todas as que começam com `prefix`. O começo é uma chave de
/// `encode_key`, cuja primeira marca nunca é `0xFF`, então sempre sobra um byte para aumentar.
pub fn key_after(prefix: &[u8]) -> Vec<u8> {
    let mut key = prefix.to_vec();
    while key.last() == Some(&u8::MAX) {
        key.pop();
    }
    if let Some(last) = key.last_mut() {
        *last += 1;
    }
    key
}

/// Sem a inversão do sinal, o complemento de dois poria os negativos depois dos positivos.
pub fn encode_row_id(row_id: i64) -> [u8; 8] {
    (row_id as u64 ^ SIGN_BIT).to_be_bytes()
}

pub fn decode_row_id(bytes: [u8; 8]) -> i64 {
    (u64::from_be_bytes(bytes) ^ SIGN_BIT) as i64
}

/// Os bits de um real positivo já sobem com o valor. Os de um negativo descem, por isso são todos
/// invertidos.
fn encode_real(number: f64) -> [u8; 8] {
    // `-0.0 == 0.0`, mas os bits são outros.
    let bits = if number == 0.0 { 0 } else { number.to_bits() };
    let is_negative = bits & SIGN_BIT != 0;
    let ordered = if is_negative { !bits } else { bits ^ SIGN_BIT };
    ordered.to_be_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_round_trips_and_truncated_row_is_refused() {
        let row = vec![
            Value::Integer(i64::MIN),
            Value::Null,
            Value::Boolean(true),
            Value::Real(f64::MIN),
            Value::Text("á".into()),
        ];
        let bytes = encode_row(&row);
        assert_eq!(decode_row(&bytes), Ok(row));
        assert!(decode_row(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn row_with_impossible_value_is_refused() {
        assert!(decode_row(&[BOOLEAN_TAG, 2]).is_err());
        assert!(decode_row(&encode_row(&[Value::Real(f64::NAN)])).is_err());
        assert!(decode_row(&encode_row(&[Value::Real(f64::INFINITY)])).is_err());
    }
}
