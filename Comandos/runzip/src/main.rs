mod crc32;
mod erro;
mod extrai;
mod inflate;
mod input;
mod mem;
mod tempo;
mod volume;
mod zip;

use std::path::{Path, PathBuf};
use std::process::exit;

use extrai::{Acao, Opcoes, Runzip};

const USO: &str = "\
runzip 0.1.1 — descompactador de arquivos .zip em Rust (inflate com janela deslizante)

Uso: runzip [-opções] arquivo[.zip] [membros...] [-x excluir...] [-d dir]

  Por padrão extrai todos os membros no diretório atual.
  Zips em vários volumes: informe o .zip (ou qualquer .zNN) e os volumes
  nome.z01, nome.z02, ... são abertos automaticamente; fatias simples
  (nome.zip.001, .002, ...) são aceitas informando o .001.
  Membros e exclusões aceitam curingas: *  ?  [abc]  [a-z]  [!x]

  -l   lista os membros (resumido)
  -v   lista os membros com detalhes (método, compressão, CRC)
  -t   testa a integridade (descompacta e confere o CRC, sem gravar)
  -p   extrai para a saída padrão (sem mensagens)
  -d   extrai dentro do diretório indicado
  -x   exclui os membros que casarem com os padrões seguintes
  -o   substitui arquivos e pastas existentes sem perguntar
  -n   nunca substitui (cancela todos os conflitos sem perguntar)
  -r   renomeia sem perguntar: nome(1), nome(2), ...
  -j   descarta os caminhos (extrai tudo no mesmo diretório)
  -q   modo silencioso (-qq ainda mais)
  -h   mostra esta ajuda
";

#[cfg(unix)]
fn restaura_sigpipe() {
    use std::os::raw::c_int;
    const SIGPIPE: c_int = 13;
    const SIG_DFL: usize = 0;
    unsafe extern "C" {
        fn signal(sig: c_int, handler: usize) -> usize;
    }
    unsafe {
        signal(SIGPIPE, SIG_DFL);
    }
}

#[cfg(not(unix))]
fn restaura_sigpipe() {}

fn main() {
    restaura_sigpipe();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        print!("{}", USO);
        exit(0);
    }

    let mut op = Opcoes::default();
    let mut zipfile: Option<String> = None;
    let mut em_exclusao = false;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        i += 1;
        if a == "-x" {
            em_exclusao = true;
            continue;
        }
        if a.len() > 1 && a.starts_with('-') {
            let flags: Vec<char> = a[1..].chars().collect();
            let mut k = 0;
            while k < flags.len() {
                match flags[k] {
                    'l' => op.listar = true,
                    'v' => {
                        op.listar = true;
                        op.verboso = true;
                    }
                    't' => op.testar = true,
                    'p' => op.pipe = true,
                    'o' => op.conflito = Some(Acao::Substituir),
                    'n' => op.conflito = Some(Acao::Cancelar),
                    'r' => op.conflito = Some(Acao::Renomear),
                    'j' => op.sem_caminho = true,
                    'q' => op.quieto += 1,
                    'h' => {
                        print!("{}", USO);
                        exit(0);
                    }
                    'd' => {
                        let resto: String = flags[k + 1..].iter().collect();
                        let dir = if !resto.is_empty() {
                            resto
                        } else if i < args.len() {
                            i += 1;
                            args[i - 1].clone()
                        } else {
                            eprintln!("runzip: -d exige um diretório");
                            exit(10);
                        };
                        op.destino = Some(PathBuf::from(dir));
                        k = flags.len();
                        continue;
                    }
                    c => {
                        eprintln!("runzip: opção desconhecida: -{}\n", c);
                        eprint!("{}", USO);
                        exit(10);
                    }
                }
                k += 1;
            }
            continue;
        }
        if zipfile.is_none() {
            zipfile = Some(a.clone());
        } else if em_exclusao {
            op.excluir.push(a.clone());
        } else {
            op.incluir.push(a.clone());
        }
    }

    let nome = match zipfile {
        Some(z) => z,
        None => {
            eprintln!("runzip: nenhum arquivo .zip informado\n");
            eprint!("{}", USO);
            exit(10);
        }
    };

    let nome = if !Path::new(&nome).exists() && Path::new(&format!("{}.zip", nome)).exists() {
        format!("{}.zip", nome)
    } else {
        nome
    };

    let arq = match zip::Archive::open(&nome) {
        Ok(a) => a,
        Err(erro::Erro::Io(e)) => {
            eprintln!(
                "runzip:  cannot find or open {}, {}.zip or {}.ZIP. ({})",
                nome, nome, nome, e
            );
            exit(extrai::NAO_ENCONTRADO);
        }
        Err(e) => {
            eprintln!("runzip:  {}: {}", nome, e);
            exit(extrai::ERRO_GRAVE);
        }
    };

    if let Some(d) = &op.destino {
        if !op.listar && !op.testar && !op.pipe && !d.is_dir() {
            if let Err(e) = std::fs::create_dir_all(d) {
                eprintln!("checkdir:  cannot create extraction directory: {}: {}", d.display(), e);
                exit(extrai::ERRO_GRAVE);
            }
        }
    }

    op.zipfile = arq.nome.clone();
    exit(Runzip::new(op, arq).executa());
}