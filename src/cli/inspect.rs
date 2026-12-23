//! `inspecionar`: os bytes de `pagebase.db` e `pagebase.wal` como estão, com os nomes de
//! `docs/formato.md`.
//!
//! Abre só para leitura, não pega a trava e não recupera nada, então funciona com o servidor de pé ou
//! morto e nunca muda o que mostra. Com outro processo escrevendo, pode ver um commit pela metade.
//! Página ou quadro estragado é mostrado como tal; nada aqui confia no que leu.

use std::fs::File;
use std::io::{self, Write};
use std::os::unix::fs::FileExt;
use std::path::Path;

use pagebase::storage::btree::node::Node;
use pagebase::storage::page::{PAGE_CONTENT, PAGE_SIZE, Page};
use pagebase::storage::pager::{DATABASE_FILE, MAGIC, WAL_FILE, header_fields};
use pagebase::storage::wal::{self, WalImage};
use pagebase::value::{Value, decode_row};

use super::ignore_closed_output;
use super::table_output::cell;

/// Bytes de uma chave mostrados em hexadecimal.
const SHOWN_KEY_BYTES: usize = 24;

pub fn run(directory: &Path, page: Option<u32>, shows_wal: bool) -> Result<(), String> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    let written =
        write_report(&mut output, directory, page, shows_wal).and_then(|()| output.flush());
    ignore_closed_output(written).map_err(|error| error.to_string())
}

fn write_report(
    output: &mut impl Write,
    directory: &Path,
    page: Option<u32>,
    shows_wal: bool,
) -> io::Result<()> {
    writeln!(
        output,
        "leitura direta dos arquivos, sem trava e sem recuperação: um commit em andamento pode aparecer pela metade"
    )?;
    let data = File::open(directory.join(DATABASE_FILE))
        .map_err(|error| io::Error::other(format!("pagebase.db: {error}")))?;
    let wal_bytes = match std::fs::read(directory.join(WAL_FILE)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    let image = wal::dump(&wal_bytes);

    if let Some(number) = page {
        let newer = image
            .frames
            .iter()
            .rposition(|frame| frame.page_number == number && frame.is_intact());
        // Página criada depois do último checkpoint ainda só existe no WAL.
        if newer.is_some() && data.metadata()?.len() <= u64::from(number) * PAGE_SIZE as u64 {
            writeln!(output, "página {number}: ainda não está em pagebase.db")?;
        } else {
            write_page(output, &data, number)?;
        }
        if let Some(index) = newer {
            writeln!(
                output,
                "  atenção: o quadro {index} do WAL tem uma imagem mais nova desta página, ainda não copiada"
            )?;
        }
    }
    if shows_wal {
        write_wal(output, wal_bytes.len(), &image)?;
    }
    if page.is_none() && !shows_wal {
        let length = data.metadata()?.len();
        writeln!(
            output,
            "pagebase.db: {length} bytes, {} página(s) de {PAGE_SIZE}",
            length / PAGE_SIZE as u64
        )?;
        write_page(output, &data, 0)?;
        writeln!(
            output,
            "pagebase.wal: {} quadro(s); use --wal para ver cada um e --pagina N para ver uma página",
            image.frames.len()
        )?;
    }
    Ok(())
}

fn write_page(output: &mut impl Write, data: &File, number: u32) -> io::Result<()> {
    let mut page = Page::zeroed();
    data.read_exact_at(page.bytes_mut(), u64::from(number) * PAGE_SIZE as u64)
        .map_err(|_| io::Error::other(format!("a página {number} não está em pagebase.db")))?;
    let kind = if number == 0 {
        " (cabeçalho do banco)"
    } else {
        ""
    };
    writeln!(output, "página {number}{kind}")?;
    let checksum = if page.clone().unseal(number).is_ok() {
        "confere"
    } else {
        "não confere"
    };
    writeln!(output, "  crc: {checksum}")?;

    if number == 0 {
        let magic = String::from_utf8_lossy(&page.bytes()[..MAGIC.len()]);
        writeln!(output, "  mágica: {}", magic.escape_default())?;
        for (name, value) in header_fields(&page) {
            writeln!(output, "  {name}: {value}")?;
        }
        return Ok(());
    }
    if page.bytes()[4..PAGE_CONTENT].iter().all(|byte| *byte == 0) {
        writeln!(output, "  tipo: livre")?;
        return writeln!(output, "  próxima página livre: {}", page.read_u32(0));
    }
    match Node::from_page(page) {
        Some(node) => write_node(output, &node),
        None => writeln!(output, "  tipo: não reconhecido"),
    }
}

fn write_node(output: &mut impl Write, node: &Node) -> io::Result<()> {
    let kind = if node.is_leaf() {
        "nó folha"
    } else {
        "nó interno"
    };
    writeln!(output, "  tipo: {kind}")?;
    writeln!(output, "  próxima folha: {}", node.next_leaf())?;
    writeln!(output, "  nível: {}", node.level())?;
    writeln!(output, "  células: {}", node.count())?;
    for index in 0..node.count() {
        let key = node.key(index);
        let shown: String = key
            .iter()
            .take(SHOWN_KEY_BYTES)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let cut = if key.len() > SHOWN_KEY_BYTES {
            "..."
        } else {
            ""
        };
        write!(
            output,
            "    {index}: chave {shown}{cut} ({} bytes)",
            key.len()
        )?;
        if !node.is_leaf() {
            writeln!(output, ", filho: página {}", node.child(index))?;
            continue;
        }
        let value = node.value(index);
        // Tabela e catálogo guardam uma linha; índice não guarda nada.
        match decode_row(value) {
            Ok(row) if !row.is_empty() => {
                let cells: Vec<_> = row
                    .iter()
                    .map(|value| match value {
                        Value::Text(_) => format!("'{}'", cell(value)),
                        other => cell(other),
                    })
                    .collect();
                writeln!(output, ", valor: ({})", cells.join(", "))?;
            }
            _ => writeln!(output, ", valor: {} bytes", value.len())?,
        }
    }
    Ok(())
}

fn write_wal(output: &mut impl Write, length: usize, image: &WalImage) -> io::Result<()> {
    writeln!(output, "pagebase.wal: {length} bytes")?;
    match &image.header {
        Some(header) => writeln!(
            output,
            "cabeçalho: mágica {}, versão do formato {}, sal {:016x}, crc {}",
            String::from_utf8_lossy(&header.magic).escape_default(),
            header.version,
            u64::from_le_bytes(header.salt),
            if header.is_checksum_ok {
                "confere"
            } else {
                "não confere"
            }
        )?,
        None => writeln!(output, "cabeçalho: ausente ou incompleto")?,
    }
    writeln!(output, "quadros: {}", image.frames.len())?;
    if !image.frames.is_empty() {
        writeln!(output, "quadro  página  marca de commit  transação  estado")?;
    }
    for (index, frame) in image.frames.iter().enumerate() {
        let state = if !frame.is_salt_current {
            "sal de outra vida do WAL"
        } else if !frame.is_checksum_ok {
            "crc não confere"
        } else {
            "íntegro"
        };
        writeln!(
            output,
            "{index:>6}  {:>6}  {:>15}  {:>9}  {state}",
            frame.page_number, frame.commit_mark, frame.transaction
        )?;
    }
    if image.header.is_some() && image.leftover_length > 0 {
        writeln!(
            output,
            "sobram {} bytes que não completam um quadro",
            image.leftover_length
        )?;
    }
    Ok(())
}
