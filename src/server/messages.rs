//! Mensagens do protocolo PostgreSQL v3 em bytes.
//!
//! Mensagem: um byte de tipo (que só falta na primeira do cliente), o tamanho em 4 bytes big-endian
//! contando ele mesmo, e o corpo. Textos terminam em zero.

use std::io::{Error, ErrorKind, Read, Result, Write};

use crate::database::{OutputColumn, TransactionStatus};
use crate::value::{Type, Value};

const MAX_MESSAGE_SIZE: usize = 8 * 1024 * 1024;

pub fn read_u8(input: &mut impl Read) -> Result<u8> {
    let mut byte = [0];
    input.read_exact(&mut byte)?;
    Ok(byte[0])
}

/// Lê o tamanho e o corpo. O tamanho vem do cliente: é conferido antes de reservar memória.
pub fn read_body(input: &mut impl Read) -> Result<Vec<u8>> {
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let body_size = (u32::from_be_bytes(length) as usize)
        .checked_sub(length.len())
        .filter(|size| *size <= MAX_MESSAGE_SIZE)
        .ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidData,
                "mensagem com tamanho inválido: o máximo é 8 MiB",
            )
        })?;
    let mut body = vec![0; body_size];
    input.read_exact(&mut body)?;
    Ok(body)
}

fn write_message(output: &mut impl Write, kind: u8, body: &[u8]) -> Result<()> {
    let length = u32::try_from(body.len() + 4)
        .map_err(|_| Error::new(ErrorKind::InvalidData, "resposta grande demais"))?;
    output.write_all(&[kind])?;
    output.write_all(&length.to_be_bytes())?;
    output.write_all(body)
}

pub fn write_authentication_ok(output: &mut impl Write) -> Result<()> {
    write_message(output, b'R', &0_u32.to_be_bytes())
}

/// `BackendKeyData`. Cancelamento não é atendido, então a chave não protege nada e vale zero.
pub fn write_backend_key(output: &mut impl Write, process_id: u32) -> Result<()> {
    let body = [process_id.to_be_bytes(), [0; 4]].concat();
    write_message(output, b'K', &body)
}

pub fn write_parameter(output: &mut impl Write, name: &str, value: &str) -> Result<()> {
    write_message(output, b'S', format!("{name}\0{value}\0").as_bytes())
}

pub fn write_ready(output: &mut impl Write, status: TransactionStatus) -> Result<()> {
    let status = match status {
        TransactionStatus::Idle => b'I',
        TransactionStatus::Implicit | TransactionStatus::Open => b'T',
        TransactionStatus::Failed => b'E',
    };
    write_message(output, b'Z', &[status])
}

pub fn write_empty_query(output: &mut impl Write) -> Result<()> {
    write_message(output, b'I', b"")
}

pub fn write_command_complete(output: &mut impl Write, tag: &str) -> Result<()> {
    write_message(output, b'C', format!("{tag}\0").as_bytes())
}

pub fn write_error(
    output: &mut impl Write,
    severity: &str,
    code: &str,
    message: &str,
) -> Result<()> {
    // A mensagem pode citar o texto do cliente; um zero no meio quebraria o campo.
    let message = message.replace('\0', " ");
    let body = format!("S{severity}\0V{severity}\0C{code}\0M{message}\0\0");
    write_message(output, b'E', body.as_bytes())
}

pub fn write_row_description(output: &mut impl Write, columns: &[OutputColumn]) -> Result<()> {
    let mut body = field_count(columns.len())?.to_vec();
    for column in columns {
        let (type_code, size): (u32, i16) = match column.column_type {
            Type::Boolean => (16, 1),
            Type::Integer => (20, 8),
            Type::Real => (701, 8),
            Type::Text => (25, -1),
        };
        body.extend_from_slice(column.name.as_bytes());
        body.push(0);
        body.extend_from_slice(&[0; 6]); // tabela e coluna de origem: não informadas
        body.extend_from_slice(&type_code.to_be_bytes());
        body.extend_from_slice(&size.to_be_bytes());
        body.extend_from_slice(&(-1_i32).to_be_bytes()); // sem modificador de tipo
        body.extend_from_slice(&[0; 2]); // formato texto
    }
    write_message(output, b'T', &body)
}

pub fn write_data_row(output: &mut impl Write, row: &[Value]) -> Result<()> {
    let mut body = field_count(row.len())?.to_vec();
    for value in row {
        if *value == Value::Null {
            body.extend_from_slice(&(-1_i32).to_be_bytes());
            continue;
        }
        let text = value.to_string();
        body.extend_from_slice(&(text.len() as u32).to_be_bytes());
        body.extend_from_slice(text.as_bytes());
    }
    write_message(output, b'D', &body)
}

fn field_count(count: usize) -> Result<[u8; 2]> {
    i16::try_from(count)
        .map(i16::to_be_bytes)
        .map_err(|_| Error::new(ErrorKind::InvalidData, "colunas demais para o protocolo"))
}
