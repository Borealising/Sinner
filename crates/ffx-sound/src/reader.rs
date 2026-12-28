//! Binary save without dependency: `State` trait and `state_fields!` macro.

/// Reader of a saved state; `ko` becomes true as soon as one reads out of bounds.
pub struct Reader<'a> {
    d: &'a [u8],
    pub o: usize,
    pub ko: bool,
}

impl<'a> Reader<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Reader { d, o: 0, ko: false }
    }
    pub fn bytes_value(&mut self, n: usize) -> &'a [u8] {
        match self.o.checked_add(n).and_then(|f| self.d.get(self.o..f)) {
            Some(s) => {
                self.o += n;
                s
            }
            None => {
                self.ko = true;
                &[]
            }
        }
    }
    pub fn rest(&self) -> usize {
        self.d.len() - self.o
    }
}

pub trait State {
    fn write_value(&self, w: &mut Vec<u8>);
    fn read_value(&mut self, r: &mut Reader);
}

macro_rules! int_state {
    ($($t:ty),*) => {$(
        impl State for $t {
            fn write_value(&self, w: &mut Vec<u8>) {
                w.extend_from_slice(&self.to_le_bytes());
            }
            fn read_value(&mut self, r: &mut Reader) {
                if let Ok(b) = r.bytes_value(std::mem::size_of::<$t>()).try_into() {
                    *self = <$t>::from_le_bytes(b);
                }
            }
        }
    )*};
}
int_state!(u8, i8, u16, i16, u32, i32, u64, i64);

impl State for bool {
    fn write_value(&self, w: &mut Vec<u8>) {
        w.push(*self as u8);
    }
    fn read_value(&mut self, r: &mut Reader) {
        *self = r.bytes_value(1).first() == Some(&1);
    }
}

impl State for usize {
    fn write_value(&self, w: &mut Vec<u8>) {
        (*self as u64).write_value(w);
    }
    fn read_value(&mut self, r: &mut Reader) {
        let mut v = 0u64;
        v.read_value(r);
        *self = v as usize;
    }
}

impl<T: State, const N: usize> State for [T; N] {
    fn write_value(&self, w: &mut Vec<u8>) {
        self.iter().for_each(|x| x.write_value(w));
    }
    fn read_value(&mut self, r: &mut Reader) {
        self.iter_mut().for_each(|x| x.read_value(r));
    }
}

impl<T: State + Default> State for Vec<T> {
    fn write_value(&self, w: &mut Vec<u8>) {
        self.len().write_value(w);
        self.iter().for_each(|x| x.write_value(w));
    }
    fn read_value(&mut self, r: &mut Reader) {
        let mut n = 0usize;
        n.read_value(r);
        // each element takes at least one byte: a larger size is a damaged file
        if n > r.rest() {
            r.ko = true;
            return;
        }
        self.clear();
        self.resize_with(n, T::default);
        self.iter_mut().for_each(|x| x.read_value(r));
    }
}

impl<T: State + Default> State for Option<T> {
    fn write_value(&self, w: &mut Vec<u8>) {
        self.is_some().write_value(w);
        if let Some(x) = self {
            x.write_value(w);
        }
    }
    fn read_value(&mut self, r: &mut Reader) {
        let mut p = false;
        p.read_value(r);
        *self = p.then(|| {
            let mut x = T::default();
            x.read_value(r);
            x
        });
    }
}

impl<A: State, B: State> State for (A, B) {
    fn write_value(&self, w: &mut Vec<u8>) {
        self.0.write_value(w);
        self.1.write_value(w);
    }
    fn read_value(&mut self, r: &mut Reader) {
        self.0.read_value(r);
        self.1.read_value(r);
    }
}

/// `state_fields!(Type: field, field, ...)`: implements `State` field by field.
macro_rules! state_fields {
    ($t:ty : $($c:ident),+ $(,)?) => {
        impl $crate::reader::State for $t {
            fn write_value(&self, w: &mut Vec<u8>) {
                $($crate::reader::State::write_value(&self.$c, w);)+
            }
            fn read_value(&mut self, r: &mut $crate::reader::Reader) {
                $($crate::reader::State::read_value(&mut self.$c, r);)+
            }
        }
    };
}
pub(crate) use state_fields;
