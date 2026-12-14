use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufWriter, Write};
use std::path::{Component, Path, PathBuf};

use crate::erro::{Erro, Resultado};
use crate::inflate;
use crate::mem::RawBuf;
use crate::tempo;
use crate::zip::{Archive, Entry};

pub const OK: i32 = 0;
pub const AVISO: i32 = 1;
pub const ERRO: i32 = 2;
pub const ERRO_GRAVE: i32 = 3;
pub const NAO_ENCONTRADO: i32 = 9;
pub const NADA_CASOU: i32 = 11;

#[derive(Default)]
pub struct Opcoes {
    pub listar: bool,
    pub verboso: bool,
    pub testar: bool,
    pub pipe: bool,
    pub quieto: u8,
    pub conflito: Option<Acao>,
    pub sem_caminho: bool,
    pub destino: Option<PathBuf>,
    pub zipfile: String,
    pub incluir: Vec<String>,
    pub excluir: Vec<String>,
}

pub struct Runzip {
    op: Opcoes,
    arq: Archive,
    status: i32,
    links: Vec<(PathBuf, Vec<u8>)>,
    dirs: Vec<(PathBuf, Option<u32>, std::time::SystemTime)>,
    pastas: HashMap<PathBuf, Option<PathBuf>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Acao {
    Cancelar,
    Substituir,
    Renomear,
}

impl Runzip {
    pub fn new(op: Opcoes, arq: Archive) -> Self {
        Runzip {
            op,
            arq,
            status: OK,
            links: Vec::new(),
            dirs: Vec::new(),
            pastas: HashMap::new(),
        }
    }

    fn piora(&mut self, s: i32) {
        if s > self.status {
            self.status = s;
        }
    }

    fn falar(&self) -> bool {
        self.op.quieto == 0 && !self.op.pipe
    }

    pub fn executa(mut self) -> i32 {
        let entries = std::mem::take(&mut self.arq.entries);

        let mut usados = vec![false; self.op.incluir.len()];
        let sel: Vec<&Entry> = entries
            .iter()
            .filter(|e| {
                let inc = if self.op.incluir.is_empty() {
                    true
                } else {
                    let mut ok = false;
                    for(i, p) in self.op.incluir.iter().enumerate() {
                        if glob(p.as_bytes(), e.name.as_bytes()) {
                            usados[i] = true;
                            ok = true;
                        }
                    }
                    ok
                };
                inc && !self.op.excluir.iter().any(|p| glob(p.as_bytes(), e.name.as_bytes()))
            })
            .collect();

        if(self.falar() || self.op.listar) && self.op.quieto < 2 {
            println!("Archive:  {}", self.op.zipfile);
            if !self.arq.comment.is_empty() && self.op.quieto == 0 {
                println!("{}", String::from_utf8_lossy(&self.arq.comment));
            }
            let n = self.arq.vol.quantidade();
            if n > 1 && self.op.quieto == 0 {
                let (pri, ult) = self.arq.vol.primeiro_e_ultimo();
                println!("  ({} volumes: {} … {})", n, pri, ult);
            }
            if self.arq.prefix > 0 {
                println!(
                    "warning [{}]:  {} extra bytes at beginning or within zipfile",
                    self.op.zipfile, self.arq.prefix
                );
            }
        }

        if self.op.listar {
            self.lista(&sel);
        } else {
            let mut erros = 0;
            for e in &sel {
                if !self.processa(e) {
                    erros += 1;
                }
            }
            if !self.op.testar && !self.op.pipe {
                self.finaliza();
            }
            if self.op.testar && self.op.quieto < 2 {
                if erros == 0 {
                    println!("No errors detected in compressed data of {}.", self.op.zipfile);
                } else {
                    println!("At least one error was detected in {}.", self.op.zipfile);
                }
            }
        }

        for (i, p) in self.op.incluir.iter().enumerate() {
            if !usados[i] {
                eprintln!("caution: filename not matched:  {}", p);
            }
        }
        if !self.op.incluir.is_empty() && sel.is_empty() {
            self.piora(NADA_CASOU);
        } else if usados.iter().any(|u| !u) {
            self.piora(AVISO);
        }
        self.status
    }

    fn lista(&self, sel: &[&Entry]) {
        let mut tot_u = 0u64;
        let mut tot_c = 0u64;
        if self.op.verboso {
            println!(" Length   Method    Size  Cmpr    Date    Time   CRC-32   Name");
            println!("--------  ------  ------- ---- ---------- ----- --------  ----");
            for e in sel {
                println!(
                    "{:>8}  {:<6} {:>8} {:>3}% {} {:08x}  {}",
                    e.usize,
                    e.method_name(),
                    e.csize,
                    razao(e.usize, e.csize),
                    e.date_time(),
                    e.crc32,
                    e.name
                );
                tot_u += e.usize;
                tot_c += e.csize;
            }
            println!("--------          -------  ---                            -------");
            println!(
                "{:>8}         {:>8} {:>3}%                            {}",
                tot_u,
                tot_c,
                razao(tot_u, tot_c),
                plural(sel.len())
            );
        } else {
            println!("  Length      Date    Time    Name");
            println!("---------  ---------- -----   ----");
            for e in sel {
                println!("{:>9}  {}   {}", e.usize, e.date_time(), e.name);
                tot_u += e.usize;
            }
            println!("---------                     -------");
            println!("{:>9}                     {}", tot_u, plural(sel.len()));
        }
    }

    fn descompacta(&mut self, e: &Entry, w: &mut dyn Write) -> Resultado<()> {
        let off = self.arq.data_offset(e)?;
        use std::io::Seek;
        self.arq.vol.seek(io::SeekFrom::Start(off))?;
        let rd = &mut self.arq.vol;
        let (crc, size) = match e.method {
            0 => inflate::store(rd, e.csize, w)?,
            8 => inflate::inflate(rd, e.csize, w)?,
            m => return Err(Erro::Metodo(m)),
        };
        if size != e.usize {
            return Err(Erro::fmt(format!(
                "bad length {}  (should be {})",
                size, e.usize
            )));
        }
        if crc != e.crc32 {
            return Err(Erro::fmt(format!(
                "bad CRC {:08x}  (should be {:08x})",
                crc, e.crc32
            )));
        }
        Ok(())
    }

    fn processa(&mut self, e: &Entry) -> bool {
        if e.is_encrypted() {
            eprintln!("   skipping: {:<22}  encrypted (not supported)", e.name);
            self.piora(AVISO);
            return true;
        }
        if !e.is_dir() && e.method != 0 && e.method != 8 {
            eprintln!(
                "   skipping: {:<22}  unsupported compression method {}",
                e.name, e.method
            );
            self.piora(AVISO);
            return true;
        }

        if self.op.testar {
            if e.is_dir() {
                return true;
            }
            if self.op.quieto == 0 {
                print!("    testing: {:<22}  ", e.name);
                let _ = io::stdout().flush();
            }
            let r = self.descompacta(e, &mut io::sink());
            return self.relata(r);
        }

        if self.op.pipe {
            if e.is_dir() {
                return true;
            }
            let out = io::stdout();
            let mut w = BufWriter::with_capacity(inflate::WSIZE, out.lock());
            let r = self.descompacta(e, &mut w);
            let _ = w.flush();
            if let Err(err) = r {
                eprintln!("runzip: {}: {}", e.name, err);
                self.piora(ERRO);
                return false;
            }
            return true;
        }

        self.extrai(e)
    }

    fn relata(&mut self, r: Resultado<()>) -> bool {
        match r {
            Ok(()) => {
                if self.op.testar && self.op.quieto == 0 {
                    println!("OK");
                } else if self.falar() {
                    println!();
                }
                true
            }
            Err(err) => {
                if self.falar() || self.op.testar {
                    println!();
                }
                match err {
                    Erro::Io(ref ioe) if ioe.kind() == io::ErrorKind::StorageFull => {
                        eprintln!("runzip: disco cheio: {}", ioe);
                        std::process::exit(50);
                    }
                    Erro::Truncado | Erro::Formato(_) => {
                        eprintln!("  error:  {}", err)
                    }
                    _ => eprintln!("  error:  {}", err),
                }
                self.piora(ERRO);
                false
            }
        }
    }

    fn extrai(&mut self, e: &Entry) -> bool {
        let rel = match self.caminho(e) {
            Some(p) => p,
            None => return true,
        };
        if e.is_dir() && self.op.sem_caminho {
            return true;
        }
        let path = match self.resolve(&rel, e.is_dir()) {
            Some(p) => p,
            None => return true,
        };
        let mostra = path.display().to_string();

        if e.is_dir() {
            if !path.is_dir() && self.falar() {
                println!("   creating: {}/", mostra.trim_end_matches('/'));
            }
            if let Err(err) = fs::create_dir_all(&path) {
                eprintln!("checkdir error:  cannot create {}: {}", mostra, err);
                self.piora(ERRO);
                return false;
            }
            self.dirs.push((path, e.unix_mode(), tempo::mtime(e)));
            return true;
        }

        if let Some(pai) = path.parent() {
            if !pai.as_os_str().is_empty() {
                if let Err(err) = fs::create_dir_all(pai) {
                    eprintln!("checkdir error:  cannot create {}: {}", pai.display(), err);
                    self.piora(ERRO);
                    return false;
                }
            }
        }

        if e.is_symlink() {
            let mut alvo = RawBuf::with_capacity(64);
            if self.falar() {
                print!("    linking: {}", mostra);
                let _ = io::stdout().flush();
            }
            let r = self.descompacta(e, &mut alvo);
            let ok = r.is_ok();
            if self.relata(r) && ok {
                self.links.push((path, alvo.to_vec()));
            }
            return ok;
        }

        if self.falar() {
            let rotulo = if e.method == 0 { " extracting: " } else { "  inflating: " };
            print!("{}{}", rotulo, mostra);
            let _ = io::stdout().flush();
        }

        let _ = fs::remove_file(&path);
        let f = match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => f,
            Err(err) => {
                if self.falar() {
                    println!();
                }
                eprintln!("error:  cannot create {}\n        {}", mostra, err);
                self.piora(ERRO);
                return false;
            }
        };
        let mut w = BufWriter::with_capacity(inflate::WSIZE, f);
        let mut r = self.descompacta(e, &mut w);
        if r.is_ok() {
            r = w.flush().map_err(Erro::from);
        }
        let ok = r.is_ok();
        self.relata(r);

        if let Ok(f) = w.into_inner() {
            restaura_atributos(&f, &path, e.unix_mode(), tempo::mtime(e));
        }
        ok
    }

    fn caminho(&mut self, e: &Entry) -> Option<PathBuf> {
        let mut nome = e.name.as_str();
        if nome.starts_with('/') {
            eprintln!("warning:  stripped absolute path spec from {}", nome);
            nome = nome.trim_start_matches('/');
            self.piora(AVISO);
        }
        let mut out = PathBuf::new();
        let mut pulou = false;
        for c in Path::new(nome).components() {
            match c {
                Component::Normal(s) => out.push(s),
                Component::ParentDir => pulou = true,
                _ => {}
            }
        }
        if pulou {
            eprintln!("warning:  skipped \"../\" path component(s) in {}", e.name);
            self.piora(AVISO);
        }
        if self.op.sem_caminho {
            out = PathBuf::from(out.file_name()?);
        }
        if out.as_os_str().is_empty() {
            None
        } else {
            Some(out)
        }
    }

    fn resolve(&mut self, rel: &Path, pasta: bool) -> Option<PathBuf> {
        let base = self.op.destino.clone().unwrap_or_default();
        let partes: Vec<Component> = rel.components().collect();
        let mut orig = PathBuf::new();
        let mut atual = PathBuf::new();

        for (i, c) in partes.iter().enumerate() {
            orig.push(c);
            if i + 1 == partes.len() && !pasta {
                atual.push(c);
                let alvo = base.join(&atual);
                let meta = match fs::symlink_metadata(&alvo) {
                    Ok(m) => m,
                    Err(_) => return Some(alvo),
                };
                return match self.conflito(&alvo, false) {
                    Acao::Cancelar => None,
                    Acao::Renomear => Some(nome_livre(&alvo, false)),
                    Acao::Substituir => {
                        if meta.is_dir() {
                            eprintln!(
                                "error:  {} é uma pasta e não pode ser substituída por um arquivo; use [r]enomear",
                                alvo.display()
                            );
                            self.piora(AVISO);
                            None
                        } else {
                            Some(alvo)
                        }
                    }
                };
            }

            if let Some(decidido) = self.pastas.get(&orig) {
                match decidido {
                    Some(p) => {
                        atual = p.clone();
                        continue;
                    }
                    None => return None,
                }
            }

            atual.push(c);
            let alvo = base.join(&atual);
            let decisao = match fs::symlink_metadata(&alvo) {
                Err(_) => Some(atual.clone()),
                Ok(meta) => match self.conflito(&alvo, true) {
                    Acao::Cancelar => {
                        if self.falar() {
                            println!("   skipping: {}/ (e todo o seu conteúdo)", alvo.display());
                        }
                        None
                    }
                    Acao::Substituir => {
                        if !meta.is_dir() {
                            let _ = fs::remove_file(&alvo);
                        }
                        Some(atual.clone())
                    }
                    Acao::Renomear => {
                        let novo = nome_livre(&alvo, true);
                        Some(atual.with_file_name(novo.file_name()?))
                    }
                },
            };
            self.pastas.insert(orig.clone(), decisao.clone());
            match decisao {
                Some(p) => atual = p,
                None => return None,
            }
        }
        Some(base.join(&atual))
    }

    fn conflito(&mut self, alvo: &Path, pasta: bool) -> Acao {
        if let Some(a) = self.op.conflito {
            return a;
        }
        let novo = nome_livre(alvo, pasta);
        let novo = novo.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let bloqueia_substituir = !pasta && alvo.is_dir();
        let stdin = io::stdin();
        loop {
            if bloqueia_substituir {
                println!("Já existe uma pasta chamada {}.", alvo.display());
                print!(
                    "  [c]ancelar, [r]enomear o arquivo para {}  (C/R = para todos): ",
                    novo
                );
            } else if pasta {
                println!("A pasta {}/ já existe.", alvo.display());
                print!(
                    "  [c]ancelar, [s]ubstituir (mesclar), [r]enomear para {}/  (C/S/R = para todos): ",
                    novo
                );
            } else {
                println!("O arquivo {} já existe.", alvo.display());
                print!(
                    "  [c]ancelar, [s]ubstituir, [r]enomear para {}  (C/S/R = para todos): ",
                    novo
                );
            }
            let _ = io::stdout().flush();
            let mut linha = String::new();
            if stdin.lock().read_line(&mut linha).unwrap_or(0) == 0 {
                println!("\n(fim da entrada: cancelando este e os próximos conflitos)");
                self.op.conflito = Some(Acao::Cancelar);
                return Acao::Cancelar;
            }
            let (acao, todos) = match linha.trim() {
                "c" => (Acao::Cancelar, false),
                "s" => (Acao::Substituir, false),
                "r" => (Acao::Renomear, false),
                "C" => (Acao::Cancelar, true),
                "S" => (Acao::Substituir, true),
                "R" => (Acao::Renomear, true),
                outra => {
                    println!("resposta inválida: [{}]", outra);
                    continue;
                }
            };
            if acao == Acao::Substituir && bloqueia_substituir {
                println!("uma pasta não pode ser substituída por um arquivo");
                continue;
            }
            if todos {
                self.op.conflito = Some(acao);
            }
            return acao;
        }
    }

    fn finaliza(&mut self) {
        for (path, alvo) in std::mem::take(&mut self.links) {
            let _ = fs::remove_file(&path);
            if let Err(err) = cria_link(&alvo, &path) {
                eprintln!("error:  cannot create symlink {}: {}", path.display(), err);
                self.piora(ERRO);
            }
        }
        let mut dirs = std::mem::take(&mut self.dirs);
        dirs.sort_by_key(|d| std::cmp::Reverse(d.0.components().count()));
        for (path, modo, t) in dirs {
            if let Ok(f) = File::open(&path) {
                restaura_atributos(&f, &path, modo, t);
            }
        }
    }
}

fn nome_livre(p: &Path, pasta: bool) -> PathBuf {
    let nome = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (base, ext) = if pasta { (nome.as_str(), "") } else { separa_extensao(&nome) };
    let (raiz, mut n) = tira_contador(base);
    loop {
        let c = p.with_file_name(format!("{}({}){}", raiz, n, ext));
        if fs::symlink_metadata(&c).is_err() {
            return c;
        }
        n += 1;
    }
}

fn separa_extensao(nome: &str) -> (&str, &str) {
    let min = nome.to_ascii_lowercase();
    for comp in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if min.ends_with(comp) && nome.len() > comp.len() {
            let i = nome.len() - comp.len();
            return (&nome[..i], &nome[i..]);
        }
    }
    match nome.rfind('.') {
        Some(i) if i > 0 => (&nome[..i], &nome[i..]),
        _ => (nome, ""),
    }
}

fn tira_contador(base: &str) -> (&str, u64) {
    if let Some(sem) = base.strip_suffix(')') {
        if let Some(i) = sem.rfind('(') {
            let num = &sem[i + 1..];
            if i > 0 && !num.is_empty() && num.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(n) = num.parse::<u64>() {
                    return (&base[..i], n + 1);
                }
            }
        }
    }
    (base, 1)
}

#[cfg(unix)]
fn cria_link(alvo: &[u8], path: &Path) -> io::Result<()> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    std::os::unix::fs::symlink(OsStr::from_bytes(alvo), path)
}

#[cfg(not(unix))]
fn cria_link(alvo: &[u8], path: &Path) -> io::Result<()> {
    fs::write(path, alvo)
}

fn restaura_atributos(f: &File, _path: &Path, modo: Option<u32>, t: std::time::SystemTime) {
    #[cfg(unix)]
    if let Some(m) = modo {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(m & 0o777));
    }
    #[cfg(not(unix))]
    let _ = modo;
    let _ = f.set_modified(t);
}

fn razao(u: u64, c: u64) -> i64 {
    if u == 0 {
        0
    } else {
        let r = 100.0 - (c as f64 * 100.0 / u as f64);
        r.round() as i64
    }
}

fn plural(n: usize) -> String {
    if n == 1 {
        "1 file".into()
    } else {
        format!("{} files", n)
    }
}

pub fn glob(pat: &[u8], s: &[u8]) -> bool {
    let (mut p, mut i) = (0usize, 0usize);
    let (mut star_p, mut star_i) = (usize::MAX, 0usize);
    while i < s.len() {
        if p < pat.len() {
            match pat[p] {
                b'*' => {
                    star_p = p;
                    star_i = i;
                    p += 1;
                    continue;
                }
                b'?' => {
                    p += 1;
                    i += 1;
                    continue;
                }
                b'[' => {
                    if let Some((casou, prox)) = classe(&pat[p..], s[i]) {
                        if casou {
                            p += prox;
                            i += 1;
                            continue;
                        }
                    } else if s[i] == b'[' {
                        p += 1;
                        i += 1;
                        continue;
                    }
                }
                c => {
                    if c == s[i] {
                        p += 1;
                        i += 1;
                        continue;
                    }
                }
            }
        }
        if star_p != usize::MAX {
            p = star_p + 1;
            star_i += 1;
            i = star_i;
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

fn classe(pat: &[u8], c: u8) -> Option<(bool, usize)> {
    let mut k = 1;
    let neg = k < pat.len() && (pat[k] == b'!' || pat[k] == b'^');
    if neg {
        k += 1;
    }
    let mut casou = false;
    let mut primeiro = true;
    while k < pat.len() && (pat[k] != b']' || primeiro) {
        primeiro = false;
        if k + 2 < pat.len() && pat[k + 1] == b'-' && pat[k + 2] != b']' {
            if pat[k] <= c && c <= pat[k + 2] {
                casou = true;
            }
            k += 3;
        } else {
            if pat[k] == c {
                casou = true;
            }
            k += 1;
        }
    }
    if k >= pat.len() {
        return None;
    }
    Some((casou != neg, k + 1))
}