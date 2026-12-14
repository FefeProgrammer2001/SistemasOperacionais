use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use crate::erro::{Erro, Resultado};

struct Segmento {
    file: File,
    nome: String,
    inicio: u64,
    tam: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tipo {
    Unico,
    Dividido,
    Fatiado,
}

pub struct Volumes {
    segs: Vec<Segmento>,
    tipo: Tipo,
    pos: u64,
    sinc: Option<(usize, u64)>,
}

impl Volumes {
    pub fn abre(nome: &str) -> Resultado<(Volumes, String)> {
        if let Some((base, larg)) = sufixo_numerico(nome) {
            let mut segs = Vec::new();
            let mut i = 1u64;
            loop {
                let n = format!("{}.{:0larg$}", base, i, larg = larg);
                match File::open(&n) {
                    Ok(f) => segs.push(segmento(f, n)?),
                    Err(e) if i == 1 => return Err(e.into()),
                    Err(_) => break,
                }
                i += 1;
            }
            let tipo = if segs.len() > 1 { Tipo::Fatiado } else { Tipo::Unico };
            let mostra = segs[0].nome.clone();
            let mut v = Volumes { segs, tipo, pos: 0, sinc: None };
            v.recalcula();
            return Ok((v, mostra));
        }

        let nome = principal(nome);
        let f = File::open(&nome)?;
        let s = segmento(f, nome.clone())?;
        Ok((Volumes { segs: vec![s], tipo: Tipo::Unico, pos: 0, sinc: None }, nome))
    }

    pub fn anexa_anteriores(&mut self, n: u32) -> Resultado<()> {
        if self.tipo == Tipo::Fatiado {
            return Err(Erro::fmt(
                "fatias .001/.002 contendo um zip dividido em discos não são suportados",
            ));
        }
        let principal = self.segs.pop().expect("volume principal");
        let base = sem_extensao(&principal.nome);
        let total = n + 1;
        for i in 1..=n {
            let cands = [format!("{}.z{:02}", base, i), format!("{}.Z{:02}", base, i)];
            let achou = cands.iter().find_map(|c| File::open(c).ok().map(|f| (f, c.clone())));
            match achou {
                Some((f, c)) => self.segs.push(segmento(f, c)?),
                None => {
                    return Err(Erro::fmt(format!(
                        "volume {} não encontrado (o zip tem {} volumes)",
                        cands[0], total
                    )))
                }
            }
        }
        self.segs.push(principal);
        self.tipo = Tipo::Dividido;
        self.recalcula();
        Ok(())
    }

    fn recalcula(&mut self) {
        let mut acc = 0;
        for s in &mut self.segs {
            s.inicio = acc;
            acc += s.tam;
        }
        self.sinc = None;
    }

    pub fn tamanho(&self) -> u64 {
        self.segs.last().map(|s| s.inicio + s.tam).unwrap_or(0)
    }

    pub fn quantidade(&self) -> usize {
        self.segs.len()
    }

    pub fn primeiro_e_ultimo(&self) -> (&str, &str) {
        (&self.segs[0].nome, &self.segs[self.segs.len() - 1].nome)
    }

    pub fn global(&self, disco: u32, off: u64) -> Resultado<u64> {
        match self.tipo {
            Tipo::Dividido => self
                .segs
                .get(disco as usize)
                .map(|s| s.inicio + off)
                .ok_or_else(|| Erro::fmt(format!("número de disco inválido: {}", disco))),
            Tipo::Unico | Tipo::Fatiado => {
                if disco != 0 {
                    Err(Erro::fmt(format!(
                        "estrutura aponta para o disco {}, mas o zip tem um só volume",
                        disco
                    )))
                } else {
                    Ok(off)
                }
            }
        }
    }
}

impl Read for Volumes {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.tamanho() {
            return Ok(0);
        }

        let pos = self.pos;
        let i = self.segs.partition_point(|s| s.inicio + s.tam <= pos);
        let s = &mut self.segs[i];
        let rel = pos - s.inicio;
        if self.sinc != Some((i, rel)) {
            s.file.seek(SeekFrom::Start(rel))?;
        }
        let max = (s.tam - rel).min(buf.len() as u64) as usize;
        let n = s.file.read(&mut buf[..max])?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                format!("o volume {} diminuiu durante a leitura", s.nome),
            ));
        }
        self.pos += n as u64;
        self.sinc = Some((i, rel + n as u64));
        Ok(n)
    }
}

impl Seek for Volumes {
    fn seek(&mut self, p: SeekFrom) -> io::Result<u64> {
        let novo = match p {
            SeekFrom::Start(n) => n as i128,
            SeekFrom::End(d) => self.tamanho() as i128 + d as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
        };
        if novo < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "posição negativa"));
        }
        self.pos = novo as u64;
        Ok(self.pos)
    }
}

fn segmento(f: File, nome: String) -> Resultado<Segmento> {
    let tam = f.metadata()?.len();
    Ok(Segmento { file: f, nome, inicio: 0, tam })
}

fn sufixo_numerico(nome: &str) -> Option<(String, usize)> {
    let(base, ext) = nome.rsplit_once('.')?;
    if ext.len() >= 3 && ext.bytes().all(|b| b.is_ascii_digit()) && !base.is_empty() {
        Some((base.to_string(), ext.len()))
    } else {
        None
    }
}

fn principal(nome: &str) -> String {
    if let Some((base, ext)) = nome.rsplit_once('.') {
        let b = ext.as_bytes();
        if b.len() >= 3 && (b[0] == b'z' || b[0] == b'Z') && b[1..].iter().all(u8::is_ascii_digit)
        {
            for e in ["zip", "ZIP"] {
                let c = format!("{}.{}", base, e);
                if Path::new(&c).exists() {
                    return c;
                }
            }
        }
    }
    nome.to_string()
}

fn sem_extensao(nome: &str) -> String {
    let p = Path::new(nome);
    match p.extension() {
        Some(_) => p.with_extension("").to_string_lossy().into_owned(),
        None => nome.to_string(),
    }
}