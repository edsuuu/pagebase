//! Resultado em texto: tabela alinhada como a do `psql`, para `pagebase sql`.
//!
//! Caractere de controle sai escapado (`\n`): um valor gravado não pode mexer no terminal.
//! ponytail: a largura conta caracteres; ideograma e emoji desalinham a coluna.

use std::io::{Result, Write};

use pagebase::database::Outcome;
use pagebase::value::{Type, Value};

pub fn write_outcome(output: &mut impl Write, outcome: &Outcome) -> Result<()> {
    match outcome {
        Outcome::Selected { columns, rows } => {
            let headers: Vec<_> = columns.iter().map(|column| column.name.as_str()).collect();
            let is_number: Vec<_> = columns
                .iter()
                .map(|column| matches!(column.column_type, Type::Integer | Type::Real))
                .collect();
            let cells = rows.iter().map(|row| row.iter().map(cell).collect());
            write_table(output, &headers, &is_number, cells.collect())
        }
        Outcome::Explained(steps) => {
            let cells = steps.iter().map(|step| vec![step.clone()]).collect();
            write_table(output, &["plano"], &[false], cells)
        }
        _ => writeln!(output, "{}", outcome.tag()),
    }
}

pub fn cell(value: &Value) -> String {
    escape(&value.to_string())
}

fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        if character.is_control() {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    escaped
}

fn write_table(
    output: &mut impl Write,
    headers: &[&str],
    is_number: &[bool],
    rows: Vec<Vec<String>>,
) -> Result<()> {
    let mut widths: Vec<_> = headers.iter().map(|name| name.chars().count()).collect();
    for row in &rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }

    let names: Vec<_> = headers
        .iter()
        .zip(&widths)
        .map(|(name, width)| format!("{name:^width$}"))
        .collect();
    write_line(output, &names)?;
    let rules: Vec<_> = widths.iter().map(|width| "-".repeat(width + 2)).collect();
    writeln!(output, "{}", rules.join("+"))?;
    for row in &rows {
        let cells: Vec<_> = row
            .iter()
            .zip(&widths)
            .zip(is_number)
            .map(|((cell, width), is_number)| {
                if *is_number {
                    format!("{cell:>width$}")
                } else {
                    format!("{cell:<width$}")
                }
            })
            .collect();
        write_line(output, &cells)?;
    }
    let noun = if rows.len() == 1 { "linha" } else { "linhas" };
    writeln!(output, "({} {noun})", rows.len())
}

fn write_line(output: &mut impl Write, cells: &[String]) -> Result<()> {
    writeln!(output, " {}", cells.join(" | ").trim_end())
}
