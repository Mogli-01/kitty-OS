# Ronda 2 — leitura quadrática de ficheiros FAT32 (`/disk`)

**Área:** Codex (`fs/fat32`, usado pelo `file_read` do kernel nos ficheiros do disco montado em `/disk`).
**Severidade:** baixa (DoS do disco partilhado e uma syscall que não se consegue matar).
**Estado:** aberta.

## A falha
`SharedFile::read_at` cria um cursor novo **em cada chamada**. O cursor parte do primeiro cluster e percorre a FAT até ao offset pedido, com uma leitura ao disco por cluster.

O `file_read` do kernel copia no máximo 512 bytes por chamada. Por isso:
- ler um ficheiro do início ao fim custa **O(N²)** leituras ao disco: N(N+1)/2 para N clusters;
- uma só chamada perto do fim de um ficheiro grande custa **O(N)** leituras. Com clusters de 512 B, um ficheiro de 4 GiB dá até 8 milhões de leituras.

Cada leitura ao virtio-blk é feita com o lock do dispositivo e as interrupções desligadas. Durante esse tempo, os outros processos que leem o disco ficam à espera. O processo atacante também não pode ser morto, porque o `kill` só atua no regresso a Ring 3.

Quem a pode explorar: qualquer processo com um handle `READ` para `/disk` (ou para um diretório de dentro), com o kernel compilado com `disk-fs`. Não é preciso um disco hostil: basta um ficheiro grande legítimo.

## A prova
O teste gera uma FAT32 válida em memória com um ficheiro de 2048 clusters de 512 B. Lê-o como o kernel o lê (blocos de 512 bytes por `SharedFile::read_at`) e conta as leituras à fonte. O teste **verifica que o ataque está bloqueado**, por isso falha enquanto a falha existir:

```
reading 2048 clusters in 512-byte calls cost 2098176 disk reads (budget 8192)
```

```sh
cargo test --release --manifest-path tests/security/redteam/2-fat32-leitura-quadratica/Cargo.toml
```

## Correção sugerida (blue team, Codex)
- Guardar no `SharedFile` a última posição visitada (índice e cluster), com um lock curto ou uma posição por handle, para a leitura sequencial voltar a ser O(N).
- Para o acesso aleatório, um índice esparso da cadeia, feito no `open` (que já valida a cadeia toda): por exemplo 1 cluster em cada 64, o que limita cada chamada a 64 passos.
- O teste passa quando a leitura sequencial custar no máximo 4 leituras por cluster. Depois de corrigida, fica como teste de regressão (estado `corrigida` no manifesto).
