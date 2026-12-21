//! What the drop-in DLLs share for their C interfaces: pointer arguments
//! and UTF-16 strings.

/// A pointer argument from the calling app.
///
/// The C API's contract is that such a pointer is null or valid for the
/// documented access until the call returns. Values come into being only as
/// arguments of the exported functions, or through [`Ptr::new`], whose
/// caller takes over that contract; the accessors rely on it. Nothing is
/// assumed about alignment, and no reference to the memory is ever formed.
#[repr(transparent)]
#[derive(Debug)]
pub struct Ptr<T>(*mut T);

impl<T> Clone for Ptr<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Ptr<T> {}

impl<T> Ptr<T> {
    /// No pointer.
    pub const NULL: Self = Self(std::ptr::null_mut());

    /// Wraps a pointer.
    ///
    /// # Safety
    /// `p` must be null or stay valid for reads and writes of whatever the
    /// function it is passed to documents. Strings must be NUL-terminated.
    pub const unsafe fn new(p: *mut T) -> Self {
        Self(p)
    }

    /// Whether the app passed null.
    pub fn is_null(self) -> bool {
        self.0.is_null()
    }

    /// The pointer itself.
    pub fn raw(self) -> *mut T {
        self.0
    }

    /// The same address as another type.
    pub fn cast<U>(self) -> Ptr<U> {
        Ptr(self.0.cast())
    }

    /// The field at `offset` bytes. Null stays null.
    pub fn at<U>(self, offset: usize) -> Ptr<U> {
        if self.is_null() {
            Ptr::NULL
        } else {
            Ptr(self.0.wrapping_byte_add(offset).cast())
        }
    }
}

impl<T: Copy> Ptr<T> {
    /// The value, `None` for a null pointer.
    pub fn get(self) -> Option<T> {
        // SAFETY: see the type; T is a plain C type in every instantiation.
        (!self.is_null()).then(|| unsafe { self.0.read_unaligned() })
    }

    /// Writes `v`, unless the pointer is null.
    pub fn set(self, v: T) {
        if !self.is_null() {
            // SAFETY: see the type.
            unsafe { self.0.write_unaligned(v) }
        }
    }

    /// Writes consecutive elements, unless the pointer is null.
    pub fn set_all(self, v: &[T]) {
        for (i, v) in v.iter().enumerate() {
            self.at::<T>(i * size_of::<T>()).set(*v);
        }
    }

    /// Reads `n` consecutive elements; empty for a null pointer.
    pub fn get_n(self, n: usize) -> Vec<T> {
        (0..n)
            .map_while(|i| self.at::<T>(i * size_of::<T>()).get())
            .collect()
    }
}

impl<T: Copy + Default + PartialEq> Ptr<T> {
    /// A NUL-terminated string without its NUL, `None` for null.
    pub fn string(self) -> Option<Vec<T>> {
        let nul = T::default();
        (!self.is_null()).then(|| {
            (0..)
                .map_while(|i| self.at::<T>(i * size_of::<T>()).get())
                .take_while(|c| *c != nul)
                .collect()
        })
    }
}

/// UTF-16 with a NUL, for Windows calls.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointers() {
        let mut b = *b"abc\0def\0";
        // SAFETY: a live local with room for every access below.
        let p = unsafe { Ptr::new(b.as_mut_ptr()) };
        assert_eq!(p.string().unwrap(), b"abc");
        // Unaligned on purpose.
        p.at::<u32>(1).set(0x0034_3332);
        assert_eq!(p.string().unwrap(), b"a234");
        assert_eq!(p.at::<u8>(5).get_n(3), b"ef\0");
        assert!(Ptr::<u8>::NULL.string().is_none());
        assert!(Ptr::<u8>::NULL.at::<u8>(4).is_null());
        Ptr::<u8>::NULL.set_all(b"x");
    }
}
