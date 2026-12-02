# tests/ — área do Codex

Os testes de integração correm o kernel no QEMU e validam a porta série e
o código de saída do dispositivo `isa-debug-exit`.

```sh
cargo xtask test                     # arranque normal
cargo xtask test-memory              # PMM, heap, paginação e MMIO em UEFI/debug
cargo xtask test-memory --bios --release
cargo xtask test-ipc --release --cpus 4
cargo test --locked -p xtask          # validação dos relatórios no host
cargo miri test --locked -p xtask     # requer rustup component add miri
```

Os testes de memória confirmam os autotestes do PMM, heap e MMIO, a auditoria
das tabelas e a mudança para a pilha guardada. Depois verificam os relatórios
dos sete autotestes de falha do kernel. A pilha IST recebe o double fault,
as páginas de código e da IDT recusam escritas, o bit NX impede executar
dados e a página de guarda após uma alocação grande apanha a escrita fora
do buffer. Os logs ficam em `build/memory-tests/<firmware>-<perfil>/`.

Os empacotadores de teste usam `initrd::stage_executable` para assinar os
ELF antes de os publicar na árvore do initrd. Para um initrd manual,
executa `cargo xtask sign <elf>...` antes de criar o arquivo, usando a
mesma chave que a build do kernel. Ver [D-084](../docs/DECISIONS.md).

O teste de IPC arranca um `init` assinado e executa 256 casos reproduzíveis
a partir de quatro sementes. Valida a ordem da fila, os limites de memória
e de mensagens, os direitos após transferência, a retenção quando os
buffers de receção são curtos e a libertação de mapeamentos. Pode correr
também com `--bios`. Os logs ficam em `build/ipc-tests/<firmware>-<perfil>/`.

Ver também as [regressões de segurança](security/redteam/README.md),
os [vetores oficiais de criptografia](crypto/README.md) e os
[alvos de fuzzing planeados](fuzz-targets.md).
