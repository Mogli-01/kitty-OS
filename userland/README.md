# userland/ — área do Codex

Programas de user space e biblioteca de syscalls.

- `shell/` contém o editor, os comandos e o programa que corre como
  `/sbin/init` nos testes QEMU.
- `syscall/` contém `kitty-syscall`, uma biblioteca `no_std` para
  binários `x86_64-unknown-none`. Um programa usa os handles que recebe
  do processo pai ou, no caso do init, do núcleo. Para ler um ficheiro,
  use `open_at`, `file_read` e `handle_close`. Um resultado curto é
  possível, pelo que o chamador repete a leitura até receber zero.
  Os números, limites e direitos estão em [FASE6.md](../docs/FASE6.md).
