use std::io::{Read, Seek, SeekFrom};
use std::ptr;

use crate::erro::{Erro, Resultado};
use crate::mem::RawBuf;
use crate::volume::Volumes;

const SIG_LOCAL: u32 = 0x0403_4b50;
const SIG_CENTRAL: u32 = 0x0201_4b50;
const SIG_EOCD: u32 = 0x0605_4b50;
const SIG_EOCD64: u32 = 0x0606_4b50;
const SIG_LOC64: u32 = 0x0706_4b50;

const EOCD_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;

#[inline]
fn rd16(b: &[u8], off: usize) -> u16 {
    assert!(off + 2 <= b.len());
    u16::from_le(unsafe { ptr::read_unaligned(b.as_ptr().add(off) as *const u16) })
}

#[inline]
fn rd32(b: &[u8], off: usize) -> u32 {
    assert!(off + 4 <= b.len());
    u32::from_le(unsafe { ptr::read_unaligned(b.as_ptr().add(off) as *const u32) })
}

#[inline]
fn rd64(b: &[u8], off: usize) -> u64 {
    assert!(off + 8 <= b.len());
    u64::from_le(unsafe { ptr::read_unaligned(b.as_ptr().add(off) as *const u64) })
}

fn read_at(f: &mut Volumes, off: u64, len: usize) -> Resultado<RawBuf> {
    let mut buf = RawBuf::zeroed(len);
    f.seek(SeekFrom::Start(off))?;
    f.read_exact(&mut buf.as_mut_slice()[..len])
        .map_err(|_| Erro::Truncado)?;
    Ok(buf)
}

pub const HOST_UNIX: u8 = 3;
pub const HOST_OSX: u8 = 19;

pub struct Entry {
    pub name: String,
    pub made_by: u16,
    pub flags: u16,
    pub method: u16,
    pub dos_time: u16,
    pub dos_date: u16,
    pub crc32: u32,
    pub csize: u64,
    pub usize: u64,
    pub disk: u32,
    pub local_offset: u64,
    pub external_attr: u32,
    pub mtime_unix: Option<i64>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }

    pub fn is_encrypted(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn host(&self) -> u8 {
        (self.made_by >> 8) as u8
    }

    pub fn unix_mode(&self) -> Option<u32> {
        match self.host() {
            HOST_UNIX | HOST_OSX => {
                let m = self.external_attr >> 16;
                if m != 0 {
                    Some(m)
                } else {
                    None
                }
            }
            _=> None,
        }
    }

    pub fn is_symlink(&self) -> bool {
        matches!(self.unix_mode(), Some(m) if m & 0o170000 == 0o120000)
    }

    pub fn method_name(&self) -> String {
        match self.method {
            0 => "Stored".into(),
            8 => {
                let lvl = ['N', 'X', 'F', 'S'][((self.flags >> 1) & 3) as usize];
                format!("Defl:{}", lvl)
            }
            9 => "Defl64".into(),
            12 => "BZip2".into(),
            14 => "LZMA".into(),
            93 => "Zstd".into(),
            m => format!("Unk:{:03}", m),
        }
    }

    pub fn date_time(&self) -> String {
        let d = self.dos_date;
        let t = self.dos_time;
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            (d >> 9) + 1980,
            (d >> 5) & 0xf,
            d & 0x1f,
            t >> 11,
            (t >> 5) & 0x3f
        )
    }
}

pub struct Archive {
    pub vol: Volumes,
    pub nome: String,
    pub entries: Vec<Entry>,
    pub comment: Vec<u8>,
    pub prefix: u64,
}

impl Archive {
    pub fn open(path: &str) -> Resultado<Archive> {
        let (mut vol, nome) = Volumes::abre(path)?;
        let flen = vol.tamanho();
        if flen < EOCD_LEN as u64 {
            return Err(Erro::fmt("arquivo pequeno demais para ser um zip"));
        }
        let tail_len = flen.min((EOCD_LEN + 0xFFFF) as u64) as usize;
        let tail_off = flen - tail_len as u64;
        let tail = read_at(&mut vol, tail_off, tail_len)?;
        let t = tail.as_slice();
        let mut found = None;
        let mut i = tail_len - EOCD_LEN;
        loop {
            if rd32(t, i) == SIG_EOCD {
                let clen = rd16(t, i + 20) as usize;
                if i + EOCD_LEN + clen <= tail_len {
                    found = Some(i);
                    break;
                }
            }
            if i == 0 {
                break;
            }
            i -= 1;
        }
        let e = found.ok_or_else(|| {
            Erro::fmt("registro de fim do diretório central não encontrado (não é um zip?)")
        })?;
        let eocd_local = tail_off + e as u64;

        let disk = rd16(t, e + 4) as u32;
        let mut cd_disk = rd16(t, e + 6) as u32;
        let mut total = rd16(t, e + 10) as u64;
        let mut cd_size = rd32(t, e + 12) as u64;
        let mut cd_off = rd32(t, e + 16) as u64;
        let clen = rd16(t, e + 20) as usize;
        let comment = t[e + EOCD_LEN..e + EOCD_LEN + clen].to_vec();

        let mut loc64: Option<(u32, u64)> = None;
        let mut discos = disk + 1;
        if eocd_local >= 20 {
            let loc = read_at(&mut vol, eocd_local - 20, 20)?;
            let l = loc.as_slice();
            if rd32(l, 0) == SIG_LOC64 {
                loc64 = Some((rd32(l, 4), rd64(l, 8)));
                discos = rd32(l, 16);
            }
        }
        if discos == 0 || discos > 0xFFFF {
            return Err(Erro::fmt(format!("número de volumes inválido: {}", discos)));
        }

        let eocd_pos = if discos > 1 {
            vol.anexa_anteriores(discos - 1)?;
            vol.global(discos - 1, eocd_local)?
        } else {
            eocd_local
        };

        let mut cd_end = eocd_pos;
        if let Some((d64, off64)) = loc64 {
            let e64_pos = vol.global(d64, off64)?;
            let e64 = read_at(&mut vol, e64_pos, 56)?;
            let b = e64.as_slice();
            if rd32(b, 0) != SIG_EOCD64 {
                return Err(Erro::fmt("registro ZIP64 de fim de diretório inválido"));
            }
            cd_disk = rd32(b, 20);
            total = rd64(b, 32);
            cd_size = rd64(b, 40);
            cd_off = rd64(b, 48);
            cd_end = e64_pos;
        }

        let cd_start = vol.global(cd_disk, cd_off)?;

        let prefix = if discos == 1 {
            cd_end.saturating_sub(cd_start.saturating_add(cd_size))
        } else {
            0
        };
        if cd_start
            .checked_add(prefix)
            .and_then(|x| x.checked_add(cd_size))
            .map_or(true, |fim| fim > vol.tamanho())
        {
            return Err(Erro::fmt("diretório central fora dos limites do arquivo"));
        }

        let cd = read_at(&mut vol, cd_start + prefix, cd_size as usize)?;
        let b = cd.as_slice();
        let mut entries = Vec::with_capacity(total.min(1 << 20) as usize);
        let mut p = 0usize;
        while p + CENTRAL_LEN <= b.len() && rd32(b, p) == SIG_CENTRAL {
            let nlen = rd16(b, p + 28) as usize;
            let xlen = rd16(b, p + 30) as usize;
            let klen = rd16(b, p + 32) as usize;
            let next = p + CENTRAL_LEN + nlen + xlen + klen;
            if next > b.len() {
                return Err(Erro::fmt("entrada do diretório central truncada"));
            }
            let flags = rd16(b, p + 8);
            let made_by = rd16(b, p + 4);
            let raw_name = &b[p + CENTRAL_LEN..p + CENTRAL_LEN + nlen];
            let extra = &b[p + CENTRAL_LEN + nlen..p + CENTRAL_LEN + nlen + xlen];

            let mut ent = Entry {
                name: decode_name(raw_name, flags & 0x800 != 0, (made_by >> 8) as u8),
                made_by,
                flags,
                method: rd16(b, p + 10),
                dos_time: rd16(b, p + 12),
                dos_date: rd16(b, p + 14),
                crc32: rd32(b, p + 16),
                csize: rd32(b, p + 20) as u64,
                usize: rd32(b, p + 24) as u64,
                disk: rd16(b, p + 34) as u32,
                local_offset: rd32(b, p + 42) as u64,
                external_attr: rd32(b, p + 38),
                mtime_unix: None,
            };
            parse_extra(&mut ent, extra, raw_name);
            entries.push(ent);
            p = next;
        }
        if(entries.len() as u64) != total && total != 0xFFFF {
            eprintln!(
                "runzip: aviso: esperava {} entradas no diretório central, encontrou {}",
                total,
                entries.len()
            );
        }

        Ok(Archive { vol, nome, entries, comment, prefix })
    }

    pub fn data_offset(&mut self, e: &Entry) -> Resultado<u64> {
        let off = self.vol.global(e.disk, e.local_offset)? + self.prefix;
        let h = read_at(&mut self.vol, off, LOCAL_LEN)?;
        let h = h.as_slice();
        if rd32(h, 0) != SIG_LOCAL {
            return Err(Erro::fmt("cabeçalho local inválido (deslocamento errado?)"));
        }
        let nlen = rd16(h, 26) as u64;
        let xlen = rd16(h, 28) as u64;
        Ok(off + LOCAL_LEN as u64 + nlen + xlen)
    }
}

fn parse_extra(e: &mut Entry, x: &[u8], raw_name: &[u8]) {
    let mut p = 0;
    while p + 4 <= x.len() {
        let id = rd16(x, p);
        let sz = rd16(x, p + 2) as usize;
        let d0 = p + 4;
        if d0 + sz > x.len() {
            break;
        }
        let d = &x[d0..d0 + sz];
        match id {
            0x0001 => {
                let mut q = 0;
                if e.usize == 0xFFFF_FFFF && q + 8 <= d.len() {
                    e.usize = rd64(d, q);
                    q += 8;
                }
                if e.csize == 0xFFFF_FFFF && q + 8 <= d.len() {
                    e.csize = rd64(d, q);
                    q += 8;
                }
                if e.local_offset == 0xFFFF_FFFF && q + 8 <= d.len() {
                    e.local_offset = rd64(d, q);
                    q += 8;
                }
                if e.disk == 0xFFFF && q + 4 <= d.len() {
                    e.disk = rd32(d, q);
                }
            }
            0x5455 => {
                if d.len() >= 5 && d[0] & 1 != 0 {
                    e.mtime_unix = Some(rd32(d, 1) as i32 as i64);
                }
            }
            0x7075 => {
                if d.len() > 5 && d[0] == 1 && rd32(d, 1) == crate::crc32::update(0, raw_name) {
                    if let Ok(s) = std::str::from_utf8(&d[5..]) {
                        e.name = s.to_string();
                    }
                }
            }
            _ => {}
        }
        p = d0 + sz;
    }
}

fn decode_name(raw: &[u8], utf8: bool, host: u8) -> String {
    let dos = matches!(host, 0 | 6 | 11 | 14);
    if utf8 || raw.is_ascii() || !dos {
        return String::from_utf8_lossy(raw).into_owned();
    }
    raw.iter()
        .map(|&b| if b < 0x80 { b as char } else { CP437[(b - 0x80) as usize] })
        .collect()
}

const CP437: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
    '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
    '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
    '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{a0}',
];