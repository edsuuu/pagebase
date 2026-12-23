//! Página de 4096 bytes, a unidade de leitura e escrita do banco, e o CRC-32 que a protege.
//!
//! Os últimos 4 bytes são a soma de verificação e só existem no arquivo de dados: em memória e no
//! WAL eles valem zero. Isso importa. Bytes seguidos do próprio CRC-32 levam qualquer CRC-32 a um
//! resto que não depende do conteúdo; com a página já selada, a soma do quadro do WAL não veria a
//! troca de uma página íntegra por outra.

use crate::error::{DATA_CORRUPTED, Error, Result};

pub const PAGE_SIZE: usize = 4096;
/// Bytes que quem usa a página pode ocupar.
pub const PAGE_CONTENT: usize = PAGE_SIZE - 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page(Box<[u8; PAGE_SIZE]>);

impl Page {
    pub fn zeroed() -> Page {
        Page(Box::new([0; PAGE_SIZE]))
    }

    pub fn bytes(&self) -> &[u8; PAGE_SIZE] {
        &self.0
    }

    pub fn bytes_mut(&mut self) -> &mut [u8; PAGE_SIZE] {
        &mut self.0
    }

    pub fn read_u32(&self, offset: usize) -> u32 {
        read_u32(&self.0[..], offset)
    }

    pub fn write_u32(&mut self, offset: usize, value: u32) {
        self.0[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    /// Cópia pronta para o arquivo de dados, com a soma de verificação no fim.
    pub fn seal(&self) -> Page {
        let mut sealed = self.clone();
        sealed.write_u32(PAGE_CONTENT, crc32(0, &self.0[..PAGE_CONTENT]));
        sealed
    }

    /// Confere a soma de uma página lida do arquivo de dados e devolve a forma de memória.
    pub fn unseal(mut self, number: u32) -> Result<Page> {
        if self.read_u32(PAGE_CONTENT) != crc32(0, &self.0[..PAGE_CONTENT]) {
            return Err(Error::new(
                DATA_CORRUPTED,
                format!("a página {number} está corrompida: a soma de verificação não confere"),
            ));
        }
        self.write_u32(PAGE_CONTENT, 0);
        Ok(self)
    }
}

pub fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    let mut field = [0; 4];
    field.copy_from_slice(&bytes[offset..offset + 4]);
    u32::from_le_bytes(field)
}

const CRC_TABLE: [u32; 256] = crc_table();

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < 256 {
        let mut remainder = index as u32;
        let mut bit = 0;
        while bit < 8 {
            remainder = if remainder & 1 == 1 {
                (remainder >> 1) ^ 0xEDB8_8320
            } else {
                remainder >> 1
            };
            bit += 1;
        }
        table[index] = remainder;
        index += 1;
    }
    table
}

/// CRC-32 do gzip. `previous` continua uma soma anterior; zero começa uma nova.
pub fn crc32(previous: u32, bytes: &[u8]) -> u32 {
    let mut remainder = !previous;
    for byte in bytes {
        let index = (remainder ^ u32::from(*byte)) & 0xFF;
        remainder = (remainder >> 8) ^ CRC_TABLE[index as usize];
    }
    !remainder
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_known_vector() {
        assert_eq!(crc32(0, b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(crc32(0, b"1234"), b"56789"), 0xCBF4_3926);
    }

    #[test]
    fn unseal_refuses_a_flipped_bit() {
        let mut page = Page::zeroed();
        page.write_u32(100, 42);
        assert_eq!(page.seal().unseal(1), Ok(page.clone()));

        let mut damaged = page.seal();
        damaged.bytes_mut()[2000] ^= 1;
        assert_eq!(damaged.unseal(1).unwrap_err().code, DATA_CORRUPTED);
    }
}
