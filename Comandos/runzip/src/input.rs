use std::io::{ErrorKind, Read};
use std::slice;

use crate::erro::{Erro, Resultado};
use crate::mem::RawBuf;

pub const INBUFSIZ: usize = 0x8000;

pub struct Input<'a> {
    src: &'a mut dyn Read,
    buf: RawBuf,
    pos: usize,
    end: usize,
    remaining: u64,
    bitbuf: u32,
    bitcnt: u32,
}

impl<'a> Input<'a> {
    pub fn new(src: &'a mut dyn Read, csize: u64) -> Self {
        Input {
            src,
            buf: RawBuf::zeroed(INBUFSIZ),
            pos: 0,
            end: 0,
            remaining: csize,
            bitbuf: 0,
            bitcnt: 0,
        }
    }

    fn fill(&mut self) -> Resultado<()> {
        if self.remaining == 0 {
            return Err(Erro::Truncado);
        }
        let want = (self.buf.len() as u64).min(self.remaining) as usize;
        let dst = unsafe { slice::from_raw_parts_mut(self.buf.as_mut_ptr(), want) };
        let n = loop {
            match self.src.read(dst) {
                Ok(0) => return Err(Erro::Truncado),
                Ok(n) => break n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        };
        self.pos = 0;
        self.end = n;
        self.remaining -= n as u64;
        Ok(())
    }

    #[inline]
    fn next_raw(&mut self) -> Resultado<u8> {
        if self.pos == self.end {
            self.fill()?;
        }

        let b = unsafe { *self.buf.as_ptr().add(self.pos) };
        self.pos += 1;
        Ok(b)
    }

    #[inline]
    pub fn byte(&mut self) -> Resultado<u8> {
        if self.bitcnt >= 8 {
            let b = self.bitbuf as u8;
            self.bitbuf >>= 8;
            self.bitcnt -= 8;
            return Ok(b);
        }
        self.next_raw()
    }

    #[inline]
    pub fn bits(&mut self, need: u32) -> Resultado<u32> {
        let mut val = self.bitbuf;
        while self.bitcnt < need {
            val |= (self.next_raw()? as u32) << self.bitcnt;
            self.bitcnt += 8;
        }
        self.bitbuf = val >> need;
        self.bitcnt -= need;
        Ok(val & ((1u32 << need) - 1))
    }

    #[inline]
    pub fn peek(&mut self, n: u32) -> Resultado<(u32, u32)> {
        while self.bitcnt < n {
            if self.pos == self.end {
                if self.remaining == 0 {
                    break;
                }
                self.fill()?;
            }
            let b = unsafe { *self.buf.as_ptr().add(self.pos) };
            self.pos += 1;
            self.bitbuf |= (b as u32) << self.bitcnt;
            self.bitcnt += 8;
        }
        Ok((self.bitbuf, self.bitcnt))
    }

    #[inline]
    pub fn consume(&mut self, n: u32) {
        self.bitbuf >>= n;
        self.bitcnt -= n;
    }

    #[inline]
    pub fn align(&mut self) {
        let r = self.bitcnt & 7;
        self.bitbuf >>= r;
        self.bitcnt -= r;
    }

    pub fn chunk(&mut self, max: usize) -> Resultado<&[u8]> {
        debug_assert!(self.bitcnt == 0);
        if self.pos == self.end {
            self.fill()?;
        }
        let n = (self.end - self.pos).min(max);
        let s = unsafe { slice::from_raw_parts(self.buf.as_ptr().add(self.pos), n) };
        self.pos += n;
        Ok(s)
    }
}