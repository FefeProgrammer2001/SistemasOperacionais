# runzip

Descompactador de arquivos `.zip` em Rust, sem dependências externas, que
reproduz a técnica do Info-ZIP `unzip`.

## Compilar

    cargo build --release
    ./target/release/runzip -h

## Uso

    runzip arquivo.zip                  # extrai tudo no diretório atual
    runzip arquivo.zip -d destino       # extrai em "destino"
    runzip -l arquivo.zip               # lista
    runzip -v arquivo.zip               # lista detalhada (método, CRC)
    runzip -t arquivo.zip               # testa a integridade
    runzip -p arquivo.zip doc.txt       # envia para a saída padrão
    runzip arquivo.zip 'src/*' -x '*.o' # seleciona/exclui por curingas
    runzip -o | -n | -j | -q | -qq      # sobrescrever / nunca / sem caminhos / silencioso

Zips em vários volumes:

    runzip backup.zip          # abre backup.z01, backup.z02, ... automaticamente
    runzip backup.z01          # equivalente: usa backup.zip como principal
    runzip backup.zip.001      # fatias simples (7-Zip, split): .001, .002, ...

Os códigos de saída são os do unzip: 0 ok, 1 aviso, 2 erro nos dados,
3 zip inválido, 9 arquivo não encontrado, 11 nenhum membro casou.

## Técnica (a mesma do unzip)

1. **Fim do arquivo primeiro**: procura o registro EOCD (`PK\5\6`) de trás
   para frente, segue para o ZIP64 se for o caso e lê o **diretório central**
   inteiro. Ele é a fonte de verdade para nomes, tamanhos, CRCs e atributos.
   Bytes extras no início (executáveis autoextraíveis) são detectados e
   compensados.
2. **Cabeçalho local** só na hora de extrair, para achar onde começam os dados.
3. **Inflate com janela deslizante de 32 KB** (`slide[]` do `inflate.c`):
   literais e cópias LZ77 são escritos numa janela circular. Quando ela enche,
   é despejada no arquivo e reaproveitada. Assim, arquivos de qualquer
   tamanho usam memória constante.
4. **Huffman por tabela de consulta** de 9 bits (como `lbits = 9`), com
   decodificação canônica bit a bit para os códigos mais longos. Trata os
   blocos stored, fixo e dinâmico.
5. **CRC-32 e tamanho conferidos** ao final de cada membro.
6. **Vários volumes** (`volumes.rs`): os volumes `nome.z01 … nome.zip` são
   lidos como um único fluxo contínuo. Cada par (disco, deslocamento) das
   estruturas do zip vira uma posição global, somando o tamanho dos volumes
   anteriores. Assim, o diretório central e os dados de um membro podem
   atravessar a fronteira entre volumes sem tratamento especial no inflate.
   O EOCD e o localizador ZIP64 do último volume dizem quantos discos
   existem. Fatias brutas `.001`, `.002`, … são apenas concatenadas. O
   Info-ZIP unzip **não** suporta isso (pede `zip -s 0` antes).
7. **Segurança como no unzip**: remove `/` inicial e componentes `..`.
   Links simbólicos e datas/permissões de diretórios são aplicados só no fim.

## Onde está o código `unsafe`

| Arquivo      | O quê |
|--------------|-------|
| `mem.rs`     | `RawBuf`: buffer com `alloc`, `alloc_zeroed`, `realloc`, `dealloc` e `ptr::copy_nonoverlapping` |
| `input.rs`   | buffer de entrada alocado à mão, lido por ponteiro cru |
| `inflate.rs` | janela deslizante: escrita por ponteiro e cópias LZ77 com `ptr::copy_nonoverlapping` ou `ptr::read`/`ptr::write` quando há sobreposição |
| `zip.rs`     | leitura little-endian com `ptr::read_unaligned` |
| `main.rs`    | `signal(SIGPIPE, SIG_DFL)` da libc, para `runzip -l x.zip \| head` terminar sem pânico |
| `tempo.rs`   | chamada a `mktime(3)` da libc com `struct tm` zerada via `ptr::write_bytes` |

Cada bloco `unsafe` tem um comentário `SAFETY:` que explica por que o acesso
é válido.

## Limitações

No momento não suporta arquivos criptografados, zips "spanned" em disquetes (todos os
volumes com o mesmo nome), nem os métodos
Deflate64, BZip2, LZMA e Zstd. Esses membros são pulados com um aviso.
