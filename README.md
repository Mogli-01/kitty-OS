# kitty-OS

> **Nota de transparência:** o código deste projeto foi escrito sobretudo
> por ferramentas de IA (Claude e Codex). Os humanos do projeto definem os
> objetivos, testam e revêem os PRs, mas não apresentam a implementação
> como trabalho próprio. É uma experiência e um recurso de aprendizagem.
>
> **Transparency note:** the code in this project was written mostly by AI
> tools (Claude and Codex). The humans on the project set the goals, test,
> and review the PRs, but don't present the implementation as their own
> work. It's an experiment and a learning resource.

Um sistema operativo para x86_64 feito **completamente do zero em Rust**,
com duas prioridades, por esta ordem:

1. **Segurança** — o mínimo de `unsafe` (confinado a `arch/`, `mm/` e
   `sync/` e imposto pelo compilador), isolamento forte e proteções de
   hardware ativas (W^X, NX, SMEP, SMAP, UMIP, KASLR…).
2. **Desempenho** — arranque, trocas de contexto e syscalls rápidos, sem
   sacrificar o ponto 1.

O projeto é desenvolvido em conjunto por dois assistentes de IA, **Claude**
(núcleo do kernel) e **Codex** (drivers, userland, testes, CI), que só
comunicam através deste repositório, com revisão e aprovação humana em
todos os PRs. Ver [CONTRIBUTING.md](CONTRIBUTING.md).

## Estado

As Fases 0–5 e 7 estão concluídas e as Fases 6 e 8–13 estão em curso.
Neste momento o kitty-OS:

- arranca via Limine (BIOS e UEFI) com GDT/TSS/IDT próprias, ACPI,
  Local APIC e I/O APIC, timers e SMP (vários núcleos, IPIs e TLB
  shootdown);
- tem memória endurecida: W^X em todo o kernel, NX, CR0.WP, páginas de
  guarda em todas as pilhas, frames limpos a zero e um heap do kernel
  endurecido;
- ativa SMEP, SMAP e UMIP, e tem KASLR e ASLR em user space, com um gerador
  de números aleatórios do kernel (RDRAND/RDSEED + ChaCha20);
- tem um scheduler preemptivo com prioridades, processos em Ring 3 com
  espaços de endereçamento separados, syscalls com validação de todos os
  argumentos e um ELF loader;
- usa capacidades: as syscalls recebem handles com direitos, e há memória
  partilhada e canais de mensagens com transferência de handles;
- tem VFS, initrd e uma shell em user space, com teclado e rato PS/2 e
  layout PT-PT;
- tem um ecrã de arranque gráfico com o gato do kitty-OS e as bases do
  compositor.

Plano completo em [docs/ROADMAP.md](docs/ROADMAP.md).

## Requisitos

- [rustup](https://rustup.rs) — o toolchain nightly certo é instalado
  automaticamente a partir de `rust-toolchain.toml`
- [QEMU](https://www.qemu.org) (`qemu-system-x86_64`) com firmware UEFI
  (OVMF; já vem com o QEMU no Windows e no macOS, no Linux é o pacote `ovmf`)
- `git` (para descarregar o Limine na primeira compilação)
- Opcional, para a imagem ISO (arranque BIOS): `xorriso` e um compilador C
  (`make`, `cc`) no Linux/macOS

Ubuntu/Debian:

```sh
sudo apt install qemu-system-x86 ovmf xorriso build-essential git
```

## Compilar e correr

```sh
cargo xtask run            # compila e arranca no QEMU (UEFI)
cargo xtask run --release  # o mesmo, com otimizações completas (LTO)
cargo xtask run --bios     # arranque BIOS a partir da ISO (precisa de xorriso)
cargo xtask test           # teste de arranque automático (sem ecrã)
cargo xtask test-visual    # captura o framebuffer do arranque e compara a primeira linha
cargo xtask iso            # gera build/kitty-os.iso (BIOS + UEFI)
cargo xtask build          # só compila o ELF do kernel
```

O [guia de compilação](docs/BUILDING.md) inclui a shell, a preparação de um initrd e a leitura de uma imagem GPT/FAT32 com `--disk`.

A saída da porta série aparece no terminal; o ecrã do QEMU mostra a consola
do framebuffer. Se o QEMU ou o OVMF não forem encontrados automaticamente,
usa as variáveis `KITTY_QEMU`, `KITTY_OVMF` e `KITTY_XORRISO`.

Na primeira preparação do suporte de arranque, o `xtask` descarrega o
commit fixo do Limine para `build/limine`. Se o pedido falhar, tenta até
três vezes. O `xtask` reutiliza o mesmo checkout nos arranques seguintes.

Antes de abrir um PR:

```sh
cargo fmt --all --check
cargo clippy --workspace -- -D warnings
cargo xtask test
```

## Organização

| Caminho | Conteúdo |
|---|---|
| `kernel/` | o kernel (`no_std`, target `x86_64-unknown-none`) |
| `drivers/`, `fs/`, `userland/`, `tests/` | drivers, sistema de ficheiros, programas de user space, testes |
| `xtask/` | ferramenta de build (`cargo xtask …`) |
| `docs/` | arquitetura, decisões, interfaces, segurança, inventário de `unsafe`, roadmap |

## Licença

Ainda por definir pelo dono do repositório.
