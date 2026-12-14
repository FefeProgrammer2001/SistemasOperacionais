use std::alloc::{alloc, alloc_zeroed, dealloc, handle_alloc_error, realloc, Layout};
use std::io;
use std::ptr;
use std::slice;

pub struct RawBuf {
    ptr: *mut u8,
    len: usize,
    cap: usize,
}

impl RawBuf {
    #[inline]
    fn layout(cap: usize) -> Layout {
        Layout::array::<u8>(cap).expect("runzip: tamanho de buffer excede o limite")
    }

    pub fn with_capacity(cap: usize) -> Self {
        let cap = cap.max(1);
        let layout = Self::layout(cap);
        let p = unsafe { alloc(layout) };
        if p.is_null() {
            handle_alloc_error(layout);
        }
        RawBuf { ptr: p, len: 0, cap }
    }

    pub fn zeroed(len: usize) -> Self {
        let cap = len.max(1);
        let layout = Self::layout(cap);
        let p = unsafe { alloc_zeroed(layout) };
        if p.is_null() {
            handle_alloc_error(layout);
        }
        RawBuf { ptr: p, len, cap }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn as_ptr(&self) -> *const u8 {
        self.ptr
    }

    #[inline]
    pub fn as_mut_ptr(&mut self) -> *mut u8 {
        self.ptr
    }

    pub fn reserve(&mut self, extra: usize) {
        let need = self.len.checked_add(extra).expect("runzip: estouro de capacidade");
        if need <= self.cap {
            return;
        }
        let new_cap = need.max(self.cap.saturating_mul(2));
        let old = Self::layout(self.cap);
        let new_layout = Self::layout(new_cap);
        let p = unsafe { realloc(self.ptr, old, new_layout.size()) };
        if p.is_null() {
            handle_alloc_error(new_layout);
        }
        self.ptr = p;
        self.cap = new_cap;
    }

    pub fn extend_from_slice(&mut self, data: &[u8]) {
        self.reserve(data.len());
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), self.ptr.add(self.len), data.len());
        }
        self.len += data.len();
    }

    #[inline]
    pub fn as_slice(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.ptr, self.len) }
    }

    #[inline]
    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    pub fn to_vec(&self) -> Vec<u8> {
        self.as_slice().to_vec()
    }
}

impl Drop for RawBuf {
    fn drop(&mut self) {
        unsafe { dealloc(self.ptr, Self::layout(self.cap)) }
    }
}

impl io::Write for RawBuf {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}