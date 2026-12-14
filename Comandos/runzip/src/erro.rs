use std::fmt;
use std::io;

#[derive(Debug)]
pub enum Erro {
    Io(io::Error),
    Formato(String),
    Truncado,
    Metodo(u16),
}

pub type Resultado<T> = Result<T, Erro>;

impl Erro {
    pub fn fmt<S: Into<String>>(msg: S) -> Self {
        Erro::Formato(msg.into())
    }
}

impl fmt::Display for Erro {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Erro::Io(e) => write!(f, "{}", e),
            Erro::Formato(m) => write!(f, "{}", m),
            Erro::Truncado => write!(f, "fim inesperado dos dados compactados"),
            Erro::Metodo(m) => write!(f, "método de compressão {} não suportado", m),
        }
    }
}

impl From<io::Error> for Erro {
    fn from(e: io::Error) -> Self {
        Erro::Io(e)
    }
}