use std::io::{Read, Write};
use std::ptr;

use crate::crc32;
use crate::erro::{Erro, Resultado};
use crate::input::Input;
use crate::mem::RawBuf;

pub const WSIZE: usize = 0x8000;
const WMASK: usize = WSIZE - 1;

const MAXBITS: usize = 15;
const MAXLCODES: usize = 286;
const MAXDCODES: usize = 30;
const MAXCODES: usize = MAXLCODES + MAXDCODES;
const FIXLCODES: usize = 288;

const LBITS: u32 = 9;
const TSIZE: usize = 1 << LBITS;

const LENS: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
    131, 163, 195, 227, 258,
];
const LEXT: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTS: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DEXT: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

#[derive(Clone, Copy, Default)]
struct Entrada {
    sym: u16,
    len: u8,
}

struct Huffman {
    count: [u16; MAXBITS + 1],
    symbol: [u16; FIXLCODES],
    table: [Entrada; TSIZE],
}

impl Huffman {
    fn new() -> Box<Self> {
        Box::new(Huffman {
            count: [0; MAXBITS + 1],
            symbol: [0; FIXLCODES],
            table: [Entrada::default(); TSIZE],
        })
    }

    fn construct(&mut self, lengths: &[u8]) -> i32 {
        let n = lengths.len();
        self.count = [0; MAXBITS + 1];
        self.table = [Entrada::default(); TSIZE];
        for &l in lengths {
            self.count[l as usize] += 1;
        }
        if self.count[0] as usize == n {
            return 0;
        }

        let mut left: i32 = 1;
        for len in 1..=MAXBITS {
            left <<= 1;
            left -= self.count[len] as i32;
            if left < 0 {
                return left;
            }
        }

        let mut offs = [0u16; MAXBITS + 1];
        for len in 1..MAXBITS {
            offs[len + 1] = offs[len] + self.count[len];
        }
        for(sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                self.symbol[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }

        let mut code: u32 = 0;
        let mut idx = 0usize;
        for len in 1..=MAXBITS {
            for _ in 0..self.count[len] {
                let sym = self.symbol[idx];
                idx += 1;
                if len as u32 <= LBITS {
                    let mut i = (code.reverse_bits() >> (32 - len)) as usize;
                    while i < TSIZE {
                        self.table[i] = Entrada { sym, len: len as u8 };
                        i += 1 << len;
                    }
                }
                code += 1;
            }
            code <<= 1;
        }
        left
    }
}

struct Saida<'a> {
    w: &'a mut dyn Write,
    crc: u32,
    size: u64,
}

impl Saida<'_> {
    #[inline]
    fn put(&mut self, data: &[u8]) -> Resultado<()> {
        self.crc = crc32::update(self.crc, data);
        self.size += data.len() as u64;
        self.w.write_all(data)?;
        Ok(())
    }
}

struct Inflater<'i, 'o> {
    inp: Input<'i>,
    out: Saida<'o>,
    slide: RawBuf,
    wp: usize,
    produced: u64,
    fixed: Option<(Box<Huffman>, Box<Huffman>)>,
}

impl<'i, 'o> Inflater<'i, 'o> {
    fn flush(&mut self) -> Resultado<()> {
        if self.wp > 0 {
            let s = unsafe { std::slice::from_raw_parts(self.slide.as_ptr(), self.wp) };
            self.out.put(s)?;
            self.wp = 0;
        }
        Ok(())
    }

    #[inline]
    fn put_byte(&mut self, b: u8) -> Resultado<()> {
        unsafe { *self.slide.as_mut_ptr().add(self.wp) = b };
        self.wp += 1;
        self.produced += 1;
        if self.wp == WSIZE {
            self.flush()?;
        }
        Ok(())
    }

    fn copy_match(&mut self, dist: usize, mut len: usize) -> Resultado<()> {
        if dist as u64 > self.produced {
            return Err(Erro::fmt("dados inválidos: distância antes do início da saída"));
        }
        let win = self.slide.as_mut_ptr();
        let mut src = (self.wp + WSIZE - dist) & WMASK;
        while len > 0 {
            let n = len.min(WSIZE - src).min(WSIZE - self.wp);
            unsafe {
                if src + n <= self.wp || self.wp + n <= src {
                    ptr::copy_nonoverlapping(win.add(src), win.add(self.wp), n);
                } else {
                    let s = win.add(src);
                    let d = win.add(self.wp);
                    for i in 0..n {
                        ptr::write(d.add(i), ptr::read(s.add(i)));
                    }
                }
            }
            self.wp += n;
            self.produced += n as u64;
            src = (src + n) & WMASK;
            len -= n;
            if self.wp == WSIZE {
                self.flush()?;
            }
        }
        Ok(())
    }

    #[inline]
    fn decode(&mut self, h: &Huffman) -> Resultado<u16> {
        let (look, avail) = self.inp.peek(LBITS)?;
        let e = h.table[look as usize & (TSIZE - 1)];
        if e.len != 0 && e.len as u32 <= avail {
            self.inp.consume(e.len as u32);
            return Ok(e.sym);
        }

        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..=MAXBITS {
            code |= self.inp.bits(1)? as i32;
            let count = h.count[len] as i32;
            if code - count < first {
                return Ok(h.symbol[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(Erro::fmt("dados inválidos: código de Huffman inexistente"))
    }

    fn stored(&mut self) -> Resultado<()> {
        self.inp.align();
        let lo = self.inp.byte()? as u16 | (self.inp.byte()? as u16) << 8;
        let nlo = self.inp.byte()? as u16 | (self.inp.byte()? as u16) << 8;
        if lo != !nlo {
            return Err(Erro::fmt("dados inválidos: tamanho de bloco armazenado corrompido"));
        }
        let mut len = lo as usize;
        let win = self.slide.as_mut_ptr();
        while len > 0 {
            let room = (WSIZE - self.wp).min(len);
            let s = self.inp.chunk(room)?;
            let n = s.len();
            unsafe { ptr::copy_nonoverlapping(s.as_ptr(), win.add(self.wp), n) };
            self.wp += n;
            self.produced += n as u64;
            len -= n;
            if self.wp == WSIZE {
                self.flush()?;
            }
        }
        Ok(())
    }

    fn codes(&mut self, lencode: &Huffman, distcode: &Huffman) -> Resultado<()> {
        loop {
            let sym = self.decode(lencode)? as usize;
            if sym < 256 {
                self.put_byte(sym as u8)?;
            } else if sym == 256 {
                return Ok(());
            } else {
                let s = sym - 257;
                if s >= 29 {
                    return Err(Erro::fmt("dados inválidos: código de comprimento inválido"));
                }
                let len = LENS[s] as usize + self.inp.bits(LEXT[s] as u32)? as usize;
                let ds = self.decode(distcode)? as usize;
                if ds >= 30 {
                    return Err(Erro::fmt("dados inválidos: código de distância inválido"));
                }
                let dist = DISTS[ds] as usize + self.inp.bits(DEXT[ds] as u32)? as usize;
                self.copy_match(dist, len)?;
            }
        }
    }

    fn fixed(&mut self) -> Resultado<()> {
        let (l, d) = match self.fixed.take() {
            Some(t) => t,
            None => {
                let mut lengths = [0u8; FIXLCODES];
                lengths[..144].fill(8);
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                lengths[280..].fill(8);
                let mut l = Huffman::new();
                l.construct(&lengths);
                let mut d = Huffman::new();
                d.construct(&[5u8; MAXDCODES]);
                (l, d)
            }
        };
        let r = self.codes(&l, &d);
        self.fixed = Some((l, d));
        r
    }

    fn dynamic(&mut self) -> Resultado<()> {
        let nlen = self.inp.bits(5)? as usize + 257;
        let ndist = self.inp.bits(5)? as usize + 1;
        let ncode = self.inp.bits(4)? as usize + 4;
        if nlen > MAXLCODES || ndist > MAXDCODES {
            return Err(Erro::fmt("dados inválidos: contagem de códigos excessiva"));
        }

        let mut lengths = [0u8; MAXCODES];
        for &o in ORDER.iter().take(ncode) {
            lengths[o] = self.inp.bits(3)? as u8;
        }
        let mut lencode = Huffman::new();
        if lencode.construct(&lengths[..19]) != 0 {
            return Err(Erro::fmt("dados inválidos: código de comprimentos incompleto"));
        }

        let mut index = 0;
        while index < nlen + ndist {
            let sym = self.decode(&lencode)?;
            if sym < 16 {
                lengths[index] = sym as u8;
                index += 1;
            } else {
                let (val, rep) = match sym {
                    16 => {
                        if index == 0 {
                            return Err(Erro::fmt("dados inválidos: repetição sem comprimento anterior"));
                        }
                        (lengths[index - 1], 3 + self.inp.bits(2)? as usize)
                    }
                    17 => (0, 3 + self.inp.bits(3)? as usize),
                    _ => (0, 11 + self.inp.bits(7)? as usize),
                };
                if index + rep > nlen + ndist {
                    return Err(Erro::fmt("dados inválidos: comprimentos em excesso"));
                }
                lengths[index..index + rep].fill(val);
                index += rep;
            }
        }
        if lengths[256] == 0 {
            return Err(Erro::fmt("dados inválidos: sem código de fim de bloco"));
        }

        let err = lencode.construct(&lengths[..nlen]);
        if err < 0 || (err > 0 && nlen - lencode.count[0] as usize != 1) {
            return Err(Erro::fmt("dados inválidos: código de literais/comprimentos incompleto"));
        }
        let mut distcode = Huffman::new();
        let err = distcode.construct(&lengths[nlen..nlen + ndist]);
        if err < 0 || (err > 0 && ndist - distcode.count[0] as usize != 1) {
            return Err(Erro::fmt("dados inválidos: código de distâncias incompleto"));
        }

        self.codes(&lencode, &distcode)
    }
}

pub fn inflate(src: &mut dyn Read, csize: u64, w: &mut dyn Write) -> Resultado<(u32, u64)> {
    let mut z = Inflater {
        inp: Input::new(src, csize),
        out: Saida { w, crc: 0, size: 0 },
        slide: RawBuf::zeroed(WSIZE),
        wp: 0,
        produced: 0,
        fixed: None,
    };
    loop {
        let last = z.inp.bits(1)?;
        match z.inp.bits(2)? {
            0 => z.stored()?,
            1 => z.fixed()?,
            2 => z.dynamic()?,
            _ => return Err(Erro::fmt("dados inválidos: tipo de bloco 3")),
        }
        if last == 1 {
            break;
        }
    }
    z.flush()?;
    Ok((z.out.crc, z.out.size))
}

pub fn store(src: &mut dyn Read, csize: u64, w: &mut dyn Write) -> Resultado<(u32, u64)> {
    let mut inp = Input::new(src, csize);
    let mut out = Saida { w, crc: 0, size: 0 };
    let mut left = csize;
    while left > 0 {
        let s = inp.chunk(left.min(usize::MAX as u64) as usize)?;
        left -= s.len() as u64;
        out.put(s)?;
    }
    Ok((out.crc, out.size))
}