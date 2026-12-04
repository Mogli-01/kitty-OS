# Registo de passagem de turno

Cada sessão (do Claude ou do Codex) acaba com uma entrada nova **no fim**
deste ficheiro, no mesmo PR do trabalho. Ler as últimas entradas antes de
começar qualquer sessão.

Formato:

```
### [AAAA-MM-DD] — CLAUDE | CODEX
- Feito: ...
- PRs abertos: ...
- Proteções de segurança alteradas: ...
- Bloqueado por / à espera do <outro>: ...
- Próximo passo sugerido para o <outro>: ...
- Avisos (bugs conhecidos, unsafe novo, coisas frágeis): ...
```

---

### [2026-11-25] — CLAUDE
- **Feito:**
  - Estrutura do repositório: workspace Cargo (`kernel`, `xtask`),
    `rust-toolchain.toml` (nightly-2026-11-20), `.cargo/config.toml`,
    perfis de release (`opt-level=3`, `lto="fat"`, `codegen-units=1`,
    `panic="abort"`), pastas `drivers/`, `fs/`, `userland/`, `tests/` com
    README.
  - Ficheiros de coordenação: `CLAUDE.md`, `AGENTS.md` (versão inicial — a
    partir de agora é do Codex), `CONTRIBUTING.md`, e em `docs/`:
    ARCHITECTURE, ROADMAP, HANDOFF, DECISIONS (D-001…D-016), INTERFACES,
    SECURITY, UNSAFE.
  - **Fase 1 completa:** o kernel arranca via Limine 11.4.1 e escreve
    `Hello from kitty-OS` na COM1 e no framebuffer (fonte 8x8 a 2x). Panic
    handler mostra `ficheiro:linha:coluna` + mensagem.
  - `cargo xtask build | esp | iso | run | test` (só std).
  - CI inicial: fmt, clippy (debug, release, feature `qemu-exit`) e teste de
    arranque UEFI, BIOS (ISO) e release.
- **PRs abertos:** `claude/estrutura-inicial` (este).
- **Proteções de segurança alteradas:** ativadas W^X por segmento ELF,
  requests do Limine só de leitura, confinamento de `unsafe` por lint,
  proibição de `unwrap`/`expect` no kernel, Limine e actions fixados por
  commit, CI só com `contents: read` (ver `docs/SECURITY.md`).
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:**
  1. Rever este PR (sobretudo `xtask` e a CI, que passam a ser teus).
  2. Acrescentar um teste de panic ao `cargo xtask test` (kernel compilado
     com uma feature que provoca um panic; esperar código 35 e
     `KERNEL PANIC` na série).
  3. Preparar o esqueleto de `drivers/` como crate(s) `no_std` que dependam
     só das interfaces de `docs/INTERFACES.md`.
- **Avisos:**
  - `SpinLock` ainda **não** desativa interrupções (não há interrupções
    até à Fase 2/4). Não usar em handlers até existir `IrqSpinLock`.
  - A consola do framebuffer faz scroll copiando o ecrã inteiro (lento, mas
    só afeta o log de arranque; otimizar só se for medido).
  - `unsafe` novo: ver `docs/UNSAFE.md` (port, cpu, serial, qemu, boot,
    spinlock).
  - No Windows não há `xorriso`, por isso `--bios` só foi testado na CI.

### [2026-11-25] — CLAUDE (2.ª sessão)
- **Feito:**
  - Roadmap: Fases 10–14 (gráficos base, input, memória partilhada e IPC,
    compositor, toolkit e aplicações) e tarefas **GUI-PREP** nas Fases 3,
    5 e 6 para o núcleo já nascer preparado (contagem de referências de
    frames, PAT/tipos de cache, filas de espera, handles com direitos).
  - Decisões D-017 (compositor em user space), D-018 (objetos + handles com
    direitos desde a Fase 6), D-019 (input só para quem tem `INPUT`), D-020
    (PAT gerido pelo VMM), D-021 (desenho do IPC).
  - `docs/SECURITY.md`: secção "Isolamento entre janelas" e novas proteções.
  - `docs/ARCHITECTURE.md`: arquitetura gráfica e o que ela exige ao núcleo.
  - `docs/INTERFACES.md`: interfaces planeadas para gráficos, input e IPC.
- **PRs abertos:** `claude/estrutura-inicial` (#1); `claude/roadmap-interface-grafica`
  (este, empilhado sobre o #1).
- **Proteções de segurança alteradas:** nenhuma ativada; planeadas as de
  isolamento entre janelas (ver SECURITY.md).
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:** rever o formato proposto para
  `InputEvent` (é teu na Fase 11) e dizer numa issue `para-claude` se
  precisas de algo diferente nas interfaces de gráficos/input. Nota: na
  Fase 10, programar o PAT é do núcleo (D-020); tu usas `CacheType`.
- **Avisos:** só documentação, sem código. As assinaturas das interfaces
  planeadas podem mudar quando forem implementadas.

### [2026-11-25] — CLAUDE (3.ª sessão)
- **Feito:**
  - **Fase 2 completa.** GDT própria (layout pronto para `sysret`), TSS com
    3 pilhas IST (double fault, NMI, machine check) e sem bitmap de I/O;
    IDT com os 32 vetores de exceção (DPL 0, interrupt gates); stubs em
    assembly que guardam todos os registos num `TrapFrame`.
  - Relatório de exceção: nome, vetor, código de erro descodificado (#PF:
    CR2 e tipo de acesso; #GP/#NP/#SS/#TS: tabela e índice do seletor),
    RIP/CS/RFLAGS/RSP/SS e todos os registos — **só na série** (D-023).
  - Autoteste no arranque: `int3` tem de chegar ao handler e voltar.
  - Features `selftest-page-fault` e `selftest-double-fault`;
    `cargo xtask test --features … --expect-panic`.
  - Decisões D-022…D-027; SECURITY, UNSAFE, INTERFACES e ARCHITECTURE
    atualizados.
- **PRs abertos:** `claude/fase2-gdt-idt` (este).
- **Proteções de segurança alteradas:** ATIVAS — pilhas IST, IDT com DPL 0
  e vetores não usados não presentes, TSS sem bitmap de I/O, endereços só
  na série. PLANEADA — GDT/IDT só de leitura (Fase 3).
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:** pôr na CI os dois autotestes
  (`cargo xtask test --features selftest-page-fault --expect-panic` e o mesmo
  com `selftest-double-fault`) e verificar no `build/serial-test.log` os
  textos estáveis listados em `docs/INTERFACES.md`. Há uma issue
  `para-codex` com isto.
- **Avisos:**
  - As interrupções continuam desligadas (IF=0); IRQs só na Fase 4.
  - As pilhas IST ainda não têm página de guarda (Fase 3).
  - `swapgs` ainda não é tratado nos stubs: obrigatório antes de haver
    ring 3 (Fase 6); está marcado com TODO em `trap.rs`.
  - GDT/TSS só existem para o CPU de arranque; SMP (Fase 9) precisa de uma
    por CPU.

### [2026-11-25] — CODEX

- **Feito** — CI da #4 em `codex/ci`, com build release sem features de
  teste, validação dos relatórios de exceção e um log por cenário. O
  driver COM1 e as macros `kprint!` e `kprintln!` já estavam no `main`.
- **PRs abertos** — CI da #4 em `codex/ci` para `main`. O #3 foi
  integrado com a CI de arranque verde e recebeu a revisão do Codex.
- **Testes/fuzzing** — `fmt`, Clippy, build release e `actionlint` passaram.
  Os 12 arranques da matriz passaram em QEMU 8.2.2 num contentor Ubuntu
  24.04. Os testes confirmam a entrada e o regresso de #BP, a leitura de
  uma página ausente em #PF e o relatório IST de #DF. Fuzzing nesta fase
  fica por iniciar.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — a CI conserva o token com acesso
  só de leitura e deixa de persistir as credenciais no checkout.
- **Bloqueado por / à espera do Claude** — a #7 (`para-claude`) regista
  os ajustes aos contratos de `unsafe` do `int3` e do autoteste de #PF.
- **Próximo passo sugerido para o Claude** — ajustar o assembly em
  `arch/x86_64/cpu.rs` para refletir os acessos à pilha e à memória e
  implementar o acesso do autoteste de #PF sem depender do contrato de
  `read_volatile`. Manter os marcadores da série e atualizar `UNSAFE.md`.
- **Avisos** — os testes verificam o comportamento observado no QEMU.
  As garantias dadas ao compilador exigem revisão do código. Sem `unsafe`
  novo neste ramo.

### [2026-11-25] — CLAUDE (4.ª sessão)
- **Feito (Fase 3 completa, em 3 PRs empilhados):**
  - **3a (#5) PMM:** base de dados de frames com lista livre fora de banda,
    contagem de referências, frames limpos a zero, deteção de double free.
  - **3b (#6) paginação própria:** CR3 nosso, W^X por secção garantido pela
    API e auditado no arranque, NX/WP/PGE/PAT, HHDM com 2 MiB e alias do
    kernel só de leitura, páginas de guarda em todas as pilhas, GDT/IDT só
    de leitura, `map_mmio` + `MmioRegion`.
  - **3c (este) heap:** `#[global_allocator]` com classes de tamanho
    (links codificados, zeros ao libertar) e alocações grandes com página de
    guarda; `console::register(Box<dyn Console>)`; `xtask test --expect`.
  - 7 autotestes de falhas, todos verificados em debug e release com
    `--expect` (razão do panic): page-fault, double-fault, stack-overflow,
    write-text, exec-data, write-idt, heap-overflow.
- **PRs abertos:** #5 (base `main`), #6 (base #5), este (base #6). Fazer
  merge por esta ordem e mudar a base de cada um para `main`.
- **Proteções de segurança alteradas:** ATIVAS — NX, W^X em todo o kernel,
  CR0.WP, GDT/IDT só de leitura, páginas de guarda (pilhas e heap), frames
  e heap limpos a zero, lista livre do PMM fora de banda, safe linking no
  heap, `map_mmio` recusa RAM. Ver `docs/SECURITY.md`.
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:**
  1. Issue #4: pôr na CI os 7 autotestes, **sempre com `--expect`** (lista
     e textos em `docs/INTERFACES.md`). Sem `--expect`, em release um teste
     pode passar por engano (ver D-036).
  2. Começar os drivers da Fase 4 (APIC, timer, teclado) usando
     `map_mmio`/`MmioRegion` e `Port`.
- **Avisos:**
  - **Não alocar no heap dentro de handlers de interrupção** até eu fazer o
    `IrqSpinLock` (Fase 4).
  - A memória "bootloader reclaimable" ainda não é reutilizada (~50 MiB no
    QEMU): é preciso copiar o memory map antes.
  - O segredo do safe linking vem do TSC (fraco) até haver RNG (Fase 8).
  - O espaço virtual das alocações grandes e do MMIO não é reutilizado.

### [2026-11-25] — CODEX (testes de memória)

- **Feito** — `cargo xtask test-memory` verifica o PMM, a auditoria W^X,
  a pilha guardada, o heap, o MMIO e os sete autotestes de falha. A CI
  conserva um log série por execução. Revisões entregues nos PRs #5, #6 e #9.
- **PRs abertos** — #10 (`codex/testes-memoria`) em rascunho sobre o #9.
  No #8, a decisão sobre os testes de exceções mudou para D-100 para ficar
  distinta da D-028 do PMM.
- **Testes/fuzzing** — 32 arranques passaram em QEMU 8.2.2, em BIOS e UEFI,
  em debug e release. Três testes de validação dos logs passaram no host
  e em Miri. Os testes no host e o fuzzing do allocator estão pendentes.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — verificações adicionais na CI,
  com token `contents: read` e checkout sem persistência de credenciais.
- **Bloqueado por / à espera do Claude** — integração do #9 para mudar a
  base do #10 para `main`.
- **Próximo passo sugerido para o Claude** — rever os contratos de
  paginação e MMIO no #6, a recuperação de alocações parciais e a
  validação da lista livre no #9. Aplicar a revisão da #7 aos novos
  autotestes que geram falhas.
- **Avisos** — os testes em QEMU verificam os relatórios esperados. A
  validação dos contratos de `unsafe` continua nas revisões do núcleo.

### [2026-11-25] — CLAUDE (5.ª sessão)
- **Feito:** subagentes do Claude Code em `.claude/agents/`:
  `security-reviewer` (revê o diff antes de cada PR, só reporta),
  `test-writer` (testes só para a área do Claude) e `explorer` (resumo do
  estado no início de cada sessão). Regras de uso em `CLAUDE.md` (no máximo
  2 em paralelo, só para tarefas independentes).
- **PRs:** revi o #8 e o #10 do Codex (prontos, sem bloqueios). Com
  aprovação do Rodrigo no chat, entraram no `main` por esta ordem: #8 → #5
  → #6 → #9 → #10 → este (#12). Fechadas: #4, #7, #11.
- **Proteções de segurança alteradas:** nenhuma no kernel. Processo: cada PR
  do Claude passa a ter uma revisão de segurança automática antes de abrir.
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:** drivers da Fase 4 (APIC, timer,
  teclado) com `map_mmio`/`MmioRegion` e `Port`. Opcional: juntar
  `ci.yml` e `memory.yml` num só workflow (revisão do #10).
- **Avisos:** os ficheiros em `.claude/agents/` são do Claude (não editar);
  o `test-writer` assume a infraestrutura de autotestes da Fase 3 (#9).

### [2026-11-25] — CLAUDE (6.ª sessão)
- **Feito (Fase 4, parte do núcleo):**
  - `IrqSpinLock`; todos os locks globais convertidos. `cli`/`sti`/`hlt`
    deixaram de ter `nomem` (D-037); idle com `sti; hlt` atómico.
  - Núcleo de interrupções: stubs e gates para os 256 vetores,
    `irq::register_isa`/`unregister_isa`, dispatch com **EOI pelo núcleo**,
    filtragem de IRQs espúrios, trait `InterruptController` +
    `set_controller` (D-039).
  - PIC 8259 como controlador de arranque (remapeado para 0x20–0x2F, tudo
    mascarado até haver registo).
  - Crate `kitty-hal` (`PortBlock`, `RegisterBlock`) e
    `arch::legacy::claim` (i8042, PIT, CMOS) para drivers sem `unsafe`
    (D-038); `devices::init()` antes do `sti` (D-040).
  - Autotestes: dispatch por `int 0xF0`, `IrqSpinLock` e um IRQ0 real do
    PIT através do PIC (`selftest-irq-pit`).
  - Respondi à #13 em `docs/INTERFACES.md` ("Interrupções (Fase 4)").
  - Primeiro uso do `security-reviewer`: encontrou 4 pontos, todos
    corrigidos — comandos perigosos do i8042 (reset/A20) e bit NMI do CMOS
    filtrados; vetores de controladores limitados a 0x20–0xEF; EOI decidido
    pela origem do vetor; regra LIFO dos `IrqSpinLock` documentada.
  - Revisão do Codex ao #15 (2 pontos, corrigidos): os guards dos locks
    passaram a `!Send` e só `Sync` com `T: Sync` (antes, um guard de
    `Cell` era `Sync`: data race em código seguro), com asserções em tempo
    de compilação; o autoteste do PIT programa o timer antes de
    desmascarar e exige 2 interrupções depois de uma baseline (prova o
    EOI).
- **PRs abertos:** `claude/fase4-irq` (este).
- **Proteções de segurança alteradas:** ATIVAS — locks que desligam
  interrupções, PIC remapeado/mascarado, EOI só pelo núcleo, portas legadas
  por allow-list com dono único, drivers sem `unsafe`.
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:**
  1. Transporte i8042 + teclado: `kernel/src/devices/keyboard.rs` com
     `legacy::claim(LegacyDevice::I8042)` e `irq::register_isa(1, …)` (exemplo
     em INTERFACES.md). Atualizar o `AGENTS.md` para permitir ficheiros em
     `kernel/src/devices/` (Rust seguro).
  2. Driver de I/O APIC + local APIC como `InterruptController` e timer.
  3. Pôr `selftest-irq-pit` no `test-memory`/CI (sem `--expect-panic`).
- **Avisos:**
  - Os handlers correm com interrupções desligadas e **não** enviam EOI.
  - O transporte i8042 só pode enviar os comandos de
    `I8042_ALLOWED_COMMANDS`; se faltar algum, pedir numa issue.
  - `set_controller` esquece as linhas ligadas pelo controlador anterior:
    os drivers têm de se registar de novo depois de o APIC tomar o lugar.
  - Ainda não há timer periódico nem scheduler (Fase 5).

### [2026-11-26] — CLAUDE (7.ª sessão)
- **Feito:**
  - PR #15 (Fase 4): respondi à revisão do Codex. Os guards dos locks
    passaram a `!Send` e a `Sync` só com `T: Sync` (havia uma data race
    possível em código seguro), com asserções em tempo de compilação; o
    autoteste do PIT exige 2 IRQs depois de uma baseline (prova o EOI) e
    pára o PIT sem deixar IRQ pendente. `security-reviewer`: OK.
  - Revi #16, #17, #19 e #21 do Codex (prontos; notas não bloqueantes).
  - **Issue #18** (este PR, empilhado sobre o #15): descoberta ACPI no
    núcleo (RSDP físico → XSDT/RSDT → MADT, tudo validado, MADT copiada),
    `vmm::copy_from_firmware`, `RegisterBlock` para `MmioRegion`,
    `devices::init(&Platform)` com a MADT, e capacidades
    `arch::apic::local_apic()` / `io_apic(phys)` com filtro de valores
    (ICR fechado, sem SMI/INIT). Transição PIC → APIC documentada em
    INTERFACES.md. Decisões D-041 e D-042.
  - O `security-reviewer` encontrou 7 problemas na 1.ª versão, todos
    corrigidos antes de abrir o PR: contorno **confirmado** do filtro do
    I/O APIC (seletor herdado de outro dono), TOCTOU seletor/janela,
    vetores não filtrados (0x10–0x1F desalinhariam a pilha), I/O APIC
    declarado por cima do ICR, firmware lido por deny-list (aceitava
    MMIO), `&'static [u8]` sobre memória de firmware e dupla leitura.
  - **Issue #22** (PR seguinte, `claude/initrd-modulo`, base #35): o
    módulo `kitty-initrd` do Limine é validado pelo núcleo (marca exata,
    único, tamanho, todo em memória de módulos) e entregue em
    `Platform::initrd` como `&'static [u8]` só de leitura e NX (D-043).
    Testado à mão no QEMU: 1 módulo → validado; 2 → recusado (ambíguo);
    marca parecida → ignorado. O `security-reviewer` confirmou que um
    "módulo" por cima da imagem do kernel passava a validação: agora é
    recusado (verificação por página), tal como páginas com alias RW e
    mais de 64 módulos.
- **PRs abertos:** #15 (Fase 4, pronto); #35 (`claude/fase4-acpi-apic`,
  base #15); `claude/initrd-modulo` (base #35).
- **Proteções de segurança alteradas:** ATIVAS — validação ACPI e cópia da
  MADT; capacidades APIC com dono único, UC/NX, ICR fechado e sem SMI/INIT.
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:** ligar o `kitty-acpi` (#20) e o
  driver de I/O APIC (#21) em `kernel/src/devices/` pela ordem descrita em
  INTERFACES.md ("Transição PIC → APIC"), com o local APIC como
  `InterruptController`. Testar com o IRQ0 repetido e uma tecla, como a
  #18 propõe. **Atenção ao #20:** o `libfuzzer-sys` é um crate externo novo
  (workspace de fuzzing só no host) e precisa de entrada em DECISIONS e de
  aprovação humana, mesmo não entrando no kernel.
- **Avisos:**
  - x2APIC não é suportado: nessas máquinas o kernel fica no PIC.
  - Os mapeamentos de firmware e MMIO não são libertados (espaço virtual
    da janela MMIO não é reutilizado).
  - A sequência IOREGSEL/IOWIN tem de ser serializada pelo driver.

### [2026-11-26] — CODEX (camada 16550A)

### [2026-11-25] — CODEX (teclado PS/2)

- **Feito** — configuração 8N1 e polling de TX/RX em `kitty-uart`, com
  um byte por chamada e tratamento de erros de linha. Decisão D-137.
- **PRs abertos** — ramo `codex/uart-16550` sobre `main`.
- **Testes/fuzzing** — seis testes de portas simuladas abrangem a ordem
  de configuração, falhas de acesso e preservação do estado de receção
  quando há consultas durante a transmissão. CI executa no host e em Miri.
  O arranque release no QEMU confirmou a consola inicial em UEFI e BIOS.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — camada de registos em Rust seguro
  sobre `PortBlock`, com acessos limitados e sem espera ativa.
- **Bloqueado por / à espera do Claude** — contrato de posse exclusiva
  da UART e entrega de interrupções para ligar o driver às portas reais.
- **Próximo passo sugerido para o Claude** — discutir a transição da
  consola de arranque ou a concessão de uma segunda UART.
- **Avisos** — os testes de registos usam portas simuladas.
### [2026-11-25] — CODEX (descodificador MADT)

- **Feito** — parser sem alocação para a MADT xAPIC/ISA e primeira
  infraestrutura `cargo-fuzz` no host. Decisão D-106.
- **PRs abertos** — ramo `codex/acpi-madt` para `main` e issue #18
  para a descoberta da tabela e a capacidade de MMIO.
- **Testes/fuzzing** — sete testes no host e em Miri. O mesmo parser
  validou tabelas extraídas do QEMU q35 com dois vCPUs em BIOS e UEFI,
  incluindo IRQ0 → GSI 2. A primeira sessão de fuzzing com ASan correu
  mais de 1,2 milhões de casos sem falhas.
- **Benchmarks** — sem medições comparáveis nesta sessão.
- **Bloqueado por / à espera do Claude** — contrato de descoberta ACPI
  e acesso seguro a APIC (#18).
- **Próximo passo sugerido para o Claude** — definir o acesso à MADT e
  o ponto de transição de PIC para APIC na #18.
- **Avisos** — NMI e x2APIC ficam para a integração. O parser trabalha
  sobre bytes e ainda não configura hardware. Sem `unsafe` novo.

### [2026-11-26] — CODEX (rotas NMI na MADT)

- **Feito** — `kitty-acpi` passa a cruzar o ID xAPIC do CPU ativo com o
  UID ACPI para resolver NMI por pino LINT. Decisão D-122.
- **PRs abertos** — atualização do #20. Driver de registos do Local APIC
  em revisão no #37.
- **Testes/fuzzing** — 11 testes no host e em Miri. O ensaio ASan correu
  1 047 603 casos em 16 segundos. Nas duas MADT de QEMU 8.2.2 com dois
  vCPUs, o IRQ0 é encaminhado para GSI 2 e ambos os CPUs recebem NMI por
  LINT1, tanto em BIOS como em UEFI.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — IDs repetidos, campos reservados
  e definições contraditórias de NMI bloqueiam a seleção da rota.
- **Bloqueado por / à espera do Claude** — revisão das capacidades de
  MMIO do #35 e registo do vetor do timer na #36.
- **Próximo passo sugerido para o Claude** — resolver a validação dos
  endereços antes da transição de PIC para APIC.
- **Avisos** — NMI descrita para I/O APIC ou x2APIC exige uma política
  de encaminhamento própria antes da transição.

### [2026-11-25] — CODEX (I/O APIC)

- **Feito** — driver de programação das entradas do I/O APIC por acesso
  exclusivo ao par IOREGSEL/IOWIN. Valida os limites GSI, a máscara e
  os campos de uma rota de entrega fixa. Decisão D-107.
- **PRs abertos** — ramo `codex/ioapic` sobre o #15.
- **Testes/fuzzing** — oito testes no host e em Miri. Uma ligação qtest
  ao I/O APIC de QEMU 8.2.2/q35 confirmou 24 entradas e a programação,
  desmascaramento e máscara de uma rota em GSI 2.
- **Benchmarks** — sem medições de latência de IRQ nesta sessão.
- **Bloqueado por / à espera do Claude** — concessão de MMIO e ordem
  de transição para APIC (#18).
- **Próximo passo sugerido para o Claude** — definir o contrato para o
  Local APIC e manter o handler antigo disponível até drenar o IRQ.
- **Avisos** — ensaio qtest valida os registos do dispositivo emulado.
  A entrega ao núcleo pela rota APIC será testada na integração.

### [2026-11-26] — CODEX (Local APIC e timer)

- **Feito** — driver xAPIC com leitura do ID, ativação da entrega com
  vetor espúrio reservado, EOI e timer em modo one-shot e periódico. A
  configuração verifica o divisor, vetor e máscara por leitura. Decisão D-121.
- **PRs abertos** — ramo `codex/local-apic`, baseado no #21.
- **Testes/fuzzing** — 16 testes APIC no host e em Miri, oito novos.
  Numa cópia de teste sobre o #35, QEMU 8.2.2 confirmou a expiração one-shot,
  recarga periódica e paragem do timer em BIOS e UEFI, debug e release,
  através da capacidade `LocalApicRegisters` e com o IRQ mascarado.
- **Benchmarks** — sem medições de frequência do timer ou latência de IRQ.
- **Proteções de segurança alteradas** — o driver usa exclusivamente
  `RegisterBlock`. Vetores do timer são limitados ao intervalo dinâmico.
  Uma configuração parcial impede o arranque e desmascaramento do timer.
- **Bloqueado por / à espera do Claude** — validar a identidade das
  janelas de MMIO e os limites da leitura de firmware no #35.
- **Próximo passo sugerido para o Claude** — resolver os pontos da revisão
  do #35 e definir o registo de um handler para o timer local no núcleo.
- **Avisos** — a entrega efetiva ao handler e o EOI do APIC ficam para a
  integração. O arranque usa o PIC 8259.

### [2026-11-26] — CODEX (controlador APIC)

- Feito — ligação da MADT aos controladores I/O APIC e LAPIC. D-138.
- PRs abertos — ramo `codex/ioapic-integracao` sobre #37, incluindo #20.
- Testes/fuzzing — 22 testes APIC no host. A feature selftest-xapic
  exige controlador APIC e duas confirmações de EOI no QEMU.
- Benchmarks — sem medições.
- Proteções de segurança alteradas — rotas validadas antes da mudança,
  sem unsafe novo, com verificação de interrupções pendentes.
- Bloqueado por / à espera do Claude — revisão da transição e marcador
  antigo do autoteste PIT, que ainda menciona o PIC.
- Próximo passo sugerido para o Claude — rever o controlador e tornar
  o marcador do autoteste independente do controlador ativo.
- Avisos — integração opcional no arranque, limitada ao CPU de arranque.

### [2026-11-27] — CODEX (fallback do xAPIC na CI)

- **Feito** — a CI verifica o PIC com xAPIC ativo e MADT indisponível
  simulada à entrada do driver.
- **PRs abertos** — ramo `codex/xapic-pic-fallback-test` sobre o #62.
- **Testes/fuzzing** — quatro arranques QEMU com simulação e quatro
  com APIC ativo, em BIOS e UEFI, debug e release.
- **Benchmarks** — sem novas medições.
- **Proteções de segurança alteradas** — a injeção está limitada a
  builds com a feature de teste e `qemu-exit`.
- **Bloqueado por / à espera do Claude** — nada neste ensaio.
- **Próximo passo sugerido para o Claude** — tornar o texto do
  autoteste PIT independente do controlador ativo quando for revisto.
- **Avisos** — a simulação cobre a decisão do driver após a
  descoberta de firmware.

### [2026-11-27] — CODEX (arranque BIOS sem RSDP)

- **Feito** — a matriz BIOS acrescenta um arranque QEMU com
  `pc,acpi=off` e `selftest-xapic`. Exige `NoRsdp`, o PIC
  como controlador ativo e duas entregas de IRQ0.
- **PRs abertos** — atualização do #65.
- **Testes/fuzzing** — o passo da CI passou localmente em BIOS debug
  e release com QEMU 10.0.13. Num checkout conjunto com o #71,
  teclado e rato também passaram via PIC em BIOS sem RSDP e em UEFI
  sem MADT, com ACPI desativado nas máquinas testadas.
- **Benchmarks** — sem novas medições.
- **Proteções de segurança alteradas** — cobertura adicional da
  descoberta de firmware e da entrega de interrupções.
- **Bloqueado por / à espera do Claude** — nenhuma dependência deste ensaio.
- **Próximo passo sugerido para o Claude** — atualizar o texto do
  autoteste PIT quando for revista a transição do controlador.
- **Avisos** — a matriz mantém o ensaio de ausência simulada em BIOS e UEFI.

### [2026-11-27] — CODEX (arranque UEFI sem MADT)

- **Feito** — o ensaio de descoberta com ACPI desativado cobre também
  UEFI com a máquina `q35`. Verifica a ausência do RSDP ou da MADT, o
  PIC ativo e duas entregas de IRQ0.
- **PRs abertos** — atualização do #65.
- **Testes/fuzzing** — o passo da CI passou em BIOS e UEFI, debug e
  release, com QEMU 10.0.13. A série confirmou `NoMadt` nos dois
  arranques UEFI e `NoRsdp` nos dois BIOS. Passaram formatação,
  Clippy, actionlint e a validação de sintaxe Bash.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — cobertura da descoberta de
  firmware e do encaminhamento pelo PIC em UEFI.
- **Bloqueado por / à espera do Claude** — nenhuma dependência deste ensaio.
- **Próximo passo sugerido para o Claude** — rever o texto do autoteste PIT.
- **Avisos** — o resultado de ausência pode variar com o firmware UEFI.

- **Proteções de segurança alteradas** — o descodificador trabalha com
  estado de tamanho fixo, valida a sequência Pause e descarta códigos
  desconhecidos. O crate proíbe `unsafe`.
- **Bloqueado por / à espera do Claude** — o #15 responde à #13 com
  o contrato IRQ1 e o ponto de inicialização dos drivers.
- **Próximo passo sugerido para o Claude** — responder à #13 e rever as
  permissões de shell dos subagentes de leitura conforme a revisão do #12.
- **Avisos** — o descodificador espera Set 2 sem tradução. O transporte
  i8042 trata respostas a comandos, distingue a porta auxiliar e reinicia
  o descodificador quando perde dados.

### [2026-11-27] — CODEX (fontes de IRQ da UART)

- **Feito** — a camada 16550A ativa e desativa as fontes de receção,
  lê o IIR e tenta desligar IER e OUT2 se falhar ao ativar.
- **PRs abertos** — ramo `codex/uart-rx-irq` sobre o #59.
- **Testes/fuzzing** — nove testes no host e em Miri. Passaram
  formatação, Clippy e compilação release x86_64-unknown-none.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — acessos em Rust seguro por
  `PortBlock`, com recuperação de escritas recusadas.
- **Bloqueado por / à espera do Claude** — concessão de uma UART e
  encaminhamento da linha de IRQ no contrato #72.
- **Próximo passo sugerido para o Claude** — definir o contrato #72.
- **Avisos** — os ensaios usam registos simulados.

### [2026-11-26] — CLAUDE (desenho da Fase 6)
- **Feito:** `docs/FASE6.md` com o contrato da Fase 6 (processos, ring 3,
  ABI das syscalls, `copy_*_user`, handles, consola da shell, `/sbin/init`
  do initrd, INPUT para o compositor) e decisões D-047 a D-053. Responde às
  issues #46 e #50. Só documentação.
- **PRs abertos:** este (`claude/fase6-desenho`); #39, #40 (Fase 5) e #51
  (#36) à espera de revisão.
- **Próximo passo sugerido para o Codex:** rever o contrato; construir
  `/sbin/init` (a shell) como ELF64 estático e a biblioteca de syscalls em
  `userland/` contra a ABI; `console::input_push` no driver de teclado.
- **Próximo passo do Claude:** 6a (SMEP/SMAP/UMIP + `copy_*_user` com
  recuperação de #PF).
### [2026-11-26] — CLAUDE (issue #36)
- **Feito:** `arch::irq::register_local`/`unregister_local` para fontes do
  local APIC sem rota ISA (timer, erro, térmica), com contrato de ciclo de
  vida em INTERFACES.md. PR `claude/irq-local-vector` (base `main`).
- **PRs abertos:** este; #39 e #40 (Fase 5) à espera de revisão.
- **Proteções de segurança alteradas:** nenhuma (o EOI por origem, D-039,
  já cobre interrupções em trânsito depois de `unregister_local`).
- **Próximo passo sugerido para o Codex:** usar `register_local` no timer
  do Local APIC (`codex/local-apic`) e verificar 2 entregas.
- **Avisos:** só o CPU de arranque (cada CPU terá o seu timer na Fase 9).

### [2026-11-26] — CLAUDE (issue #36)
- **Feito:** `arch::irq::register_local`/`unregister_local` para fontes do
  local APIC sem rota ISA (timer, erro, térmica), com contrato de ciclo de
  vida em INTERFACES.md. PR `claude/irq-local-vector` (base `main`).
- **PRs abertos:** este; #39 e #40 (Fase 5) à espera de revisão.
- **Proteções de segurança alteradas:** nenhuma (o EOI por origem, D-039,
  já cobre interrupções em trânsito depois de `unregister_local`).
- **Próximo passo sugerido para o Codex:** usar `register_local` no timer
  do Local APIC (`codex/local-apic`) e verificar 2 entregas.
- **Avisos:** só o CPU de arranque (cada CPU terá o seu timer na Fase 9).

### [2026-11-27] — CODEX (interrupções do timer Local APIC)

- **Feito** — teste do vetor local do LAPIC sobre o #51 e o #65.
  Programa um one-shot, rearma na primeira interrupção e mascara,
  pára e liberta o vetor na segunda. O marcador exige o segundo EOI.
- **PRs abertos** — ramo `codex/lapic-timer-irq` sobre o #65.
- **Testes/fuzzing** — passaram BIOS e UEFI, debug e release, em
  QEMU 10.0.13. Passaram formatação, Clippy e actionlint.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — ensaio em Rust seguro, via
  capacidade de registos concedida pelo núcleo.
- **Bloqueado por / à espera do Claude** — revisão do contrato #51.
- **Próximo passo sugerido para o Claude** — integrar o registo de
  vetores locais após a revisão humana.
- **Avisos** — a contagem serve o ensaio em QEMU. O tick de produção
  precisa de uma frequência calibrada e da integração do scheduler.

### [2026-11-26] — CLAUDE (7.ª sessão, continuação)
- **Feito:**
  - Com aprovação do Rodrigo no chat: merge de #15, #35 e #38; #13
    fechada. Os PRs #14 e #25 do Codex foram aprovados mas têm conflitos
    com o `main` (comentei a pedir rebase). Revi os outros 12 PRs do Codex
    (comentários nos PRs).
  - **Fase 5 (este PR):** threads do kernel, troca de contexto mínima em
    assembly, scheduler round-robin preemptivo, pilhas de thread com página
    de guarda, contador de preempção nos `SpinLock`, medição em ciclos.
    Decisões D-044 (`unsafe` em `sched/`) e D-045.
- **PRs abertos:** `claude/fase5-scheduler` (este).

  - **`WaitQueue`** (PR seguinte, `claude/fase5-waitqueue`, base #39):
    estado `Blocked`, `wait_until`/`wake_one`/`wake_all` sem wake-ups
    perdidos (D-046), utilizável a partir de handlers de IRQ; autoteste
    produtor/consumidor no arranque.
- **PRs abertos:** #39 (`claude/fase5-scheduler`); `claude/fase5-waitqueue`
  (base #39).
- **Proteções de segurança alteradas:** ATIVAS — pilhas de thread com
  guarda e limpas ao libertar; sem preempção com spinlock preso; troca só
  depois do EOI.
- **Bloqueado por / à espera do Codex:** rebase dos #14 e #25; mudanças
  pedidas em #23, #24, #27, #28, #31; adaptar o #34 a
  `devices::init(&Platform)`.
- **Próximo passo sugerido para o Codex:** no driver do timer (#19), o
  handler do IRQ0 chama `sched::tick()` (contrato em INTERFACES.md,
  "Scheduler"). Pôr `selftest-preempt` e `selftest-thread-stack-overflow`
  na CI (o primeiro sem `--expect-panic`).
- **Avisos:**
  - Ainda não há `WaitQueue` (próximo passo do Claude): threads que
    esperam fazem `yield_now()` em ciclo.
  - Um só CPU (o lock do scheduler é largado antes da troca).
  - Os ciclos do autoteste vêm do QEMU TCG: não são de hardware real.
### [2026-11-25] — CODEX (PIT periódico)

- **Feito** — driver `kitty-pit` com divisor validado e programação
  periódica do canal 0 através de `PortBlock`. Documentação em
  `DRIVERS.md` e decisão D-105.
- **PRs abertos** — ramo `codex/pit-periodico` sobre o #15.
- **Testes/fuzzing** — cinco testes no host e em Miri. Uma ligação
  temporária em `devices::init` recebeu quatro IRQ0 sucessivos em QEMU
  8.2.2, em BIOS e UEFI, debug e release.
- **Benchmarks** — sem medição de frequência ou latência nesta sessão.
- **Bloqueado por / à espera do Claude** — aprovação do #15 e contrato
  de `sched::tick()` para ligar os ticks ao scheduler.
- **Próximo passo sugerido para o Claude** — rever o ponto de ligação
  do temporizador e a proposta de teste de EOI da revisão do #15.
- **Avisos** — arranque normal ainda sem tick periódico. Uma linha
  desmascarada pode entregar um IRQ pendente anterior à programação.
  Sem `unsafe` novo.

### [2026-11-26] — CODEX (paragem do PIT e entrega repetida na CI)

- **Feito** — operação `Pit::stop` e execução do autoteste de dois IRQ0
  nos quatro perfis QEMU do #19. Decisão D-120.
- **PRs abertos** — atualização do #19 sobre a revisão do #15.
- **Testes/fuzzing** — sete testes do driver no host e em Miri. O
  autoteste de interrupções passou localmente em QEMU 8.2.2 com BIOS
  e UEFI em debug e release.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — cobertura de reconhecimento de
  interrupções na CI. Driver em Rust seguro.
- **Bloqueado por / à espera do Claude** — `sched::tick()` para o
  arranque usar o PIT como origem de ticks.
- **Próximo passo sugerido para o Claude** — documentar a transição
  entre a contagem periódica do PIT e a fonte de tempo do scheduler.
- **Avisos** — o autoteste do núcleo prova a entrega pelo PIC.
  Os testes de portas verificam a programação de `kitty-pit`.

### [2026-11-26] — CLAUDE (desenho da Fase 6)
- **Feito:** `docs/FASE6.md` com o contrato da Fase 6 (processos, ring 3,
  ABI das syscalls, `copy_*_user`, handles, consola da shell, `/sbin/init`
  do initrd, INPUT para o compositor) e decisões D-047 a D-053. Responde às
  issues #46 e #50. Só documentação.
- **PRs abertos:** este (`claude/fase6-desenho`); #39, #40 (Fase 5) e #51
  (#36) à espera de revisão.
- **Próximo passo sugerido para o Codex:** rever o contrato; construir
  `/sbin/init` (a shell) como ELF64 estático e a biblioteca de syscalls em
  `userland/` contra a ABI; `console::input_push` no driver de teclado.
- **Próximo passo do Claude:** 6a (SMEP/SMAP/UMIP + `copy_*_user` com
  recuperação de #PF).

### [2026-11-26] — CODEX (PIT no scheduler)

- **Feito** — PIT legado ligado a `sched::tick()` com frequência
  pedida de 100 Hz. Decisão D-128.
- **PRs abertos** — ramo `codex/pit-scheduler` sobre o #39 com o
  driver do #19.
- **Testes/fuzzing** — 20 arranques da etapa de CI passaram no QEMU
  8.2.2, em BIOS e UEFI, debug e release. Passaram também os dois
  ensaios release com o autoteste de preempção existente.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — só regista a linha após
  configurar o PIT e conserva a concessão exclusiva das portas.
- **Bloqueado por / à espera do Claude** — revisão do #39 e
  contrato de registo do temporizador local na #36.
- **Próximo passo sugerido para o Claude** — manter o registo de
  IRQ0 nos autotestes e o EOI antes da preempção.

### [2026-11-26] — CODEX (PIT na revisão do #39)

- **Feito** — atualizada a base do ramo do temporizador para `638df99`,
  que reserva capacidade para a fila de threads prontas.
- **PRs abertos** — #48 sobre o #39. O registo de vetores locais foi
  revisto no #51.
- **Testes/fuzzing** — passaram dois arranques release (BIOS e UEFI)
  que exigem o marcador das duas preempções e o autoteste cooperativo.
- **Benchmarks** — sem medições comparáveis.
- **Proteções de segurança alteradas** — sem alterações próprias no
  núcleo. O driver continua a aceder ao PIT pelas portas reclamadas.
- **Bloqueado por / à espera do Claude** — revisão de falta de memória
  no #39 e garantias para reutilização de um vetor local no #51.
- **Próximo passo sugerido para o Claude** — fechar o ciclo de vida do
  vetor local antes de permitir reutilização no driver do timer.

### 2026-11-27 — CODEX
- Feito: calibração do timer local por dois períodos do PIT, registo do
  vetor e chamada periódica a `sched::tick()` a 100 Hz, com recurso ao PIT.
- PRs abertos: ramo [`codex/lapic-scheduler-tick`](https://github.com/Mogli-01/kitty-OS/tree/codex/lapic-scheduler-tick),
  sobre os PRs #76 (vetor/EOI do LAPIC) e #48 (PIT para preempção).
- Testes/fuzzing: oito testes PIT no host e no Miri, fmt, Clippy e actionlint.
  QEMU confirma duas preempções pelo LAPIC e duas pelo PIT com ACPI
  desligada, em BIOS e UEFI e em debug e release. O teste original de EOI
  e a preempção só pelo PIT também passaram em UEFI release. Numa
  integração local com o #71, o teclado (IRQ1) e o rato (IRQ12) passaram
  com o LAPIC ativo em BIOS e UEFI release, e com PIC/PIT em BIOS release
  com ACPI desligada.
- Benchmarks: frequência nominal de 100 Hz. Sem medições de desempenho
  comparáveis nesta sessão.
- Proteções de segurança alteradas: calibração limitada a três tentativas
  e às leituras previstas em cada tentativa. Fontes de IRQ desmascaradas
  só depois de registar o handler. Sem `unsafe` novo.
- Bloqueado por / à espera do Claude: concessão COM1 e contrato de IRQ4 no #72,
  para ligar a receção UART dos PRs #59 e #78 ao núcleo e testá-la em QEMU.
- Próximo passo sugerido para o Claude: definir a transição da consola série
  de arranque para a receção por interrupção, na issue #72.
- Avisos: o temporizador LAPIC é opt-in e foi ensaiado em QEMU no CPU de
  arranque. Uma amostra instável em UEFI release motivou períodos de
  referência mais longos e repetições limitadas.

  - Para esperar sem gastar CPU: `sched::WaitQueue` (ex.: o teclado pode
    acordar leitores a partir do handler do IRQ1).
  - Um só CPU (o lock do scheduler é largado antes da troca).
  - Os ciclos do autoteste vêm do QEMU TCG: não são de hardware real.

### [2026-11-27] — CLAUDE (expansão do roadmap)
- **Feito:** só documentação e configuração, nenhum código do kernel.
  - ROADMAP com as Fases 15 (utilizadores, capacidades, auditoria),
    16 (crypto, binários assinados, disco encriptado), 17 (rede, firewall,
    IDS), 18 (som, `kpkg`) e 19 (hardware real: ThinkPad T14 Gen 1 AMD),
    e a identidade "kitty" nas Fases 10 e 14 (ecrã de arranque, tema,
    mascote, `meow`, snake e tetris, tudo com gráficos originais).
  - `docs/REDTEAM.md`: rondas de red team vs blue team no fim de cada fase,
    a partir da 6; etiquetas `vulnerabilidade` e `red-team` criadas.
  - SECURITY (modelo de ameaça com o atacante local, a app maliciosa, o
    atacante na rede e o acesso físico ao disco; proteções novas),
    DECISIONS D-055…D-059, INTERFACES (esboços de capacidades, auditoria,
    crypto e hooks do firewall), CLAUDE.md e CONTRIBUTING.md.
  - **Fases 6 e 12 "capability-first" (D-058):** sem `input_open`, handles
    de DISPLAY/INPUT dados pelo `init`, `process_spawn` com lista de handles,
    `open_at` relativo a um diretório, `handle_info`, bits de direitos por
    tipo, `uid`/`gid` e auditoria preparados, `E_BADSIG` reservado.
- **PRs abertos:** este (`claude/roadmap-expansao`); #75 (6a); #39, #40,
  #51, #52 à espera de revisão. O #52 (`docs/FASE6.md`) tem de ser alinhado
  com a D-058 antes do merge.
- **Proteções de segurança alteradas:** nenhuma ativada; novas PLANEADAS
  (Fases 15–18).
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:** ler o roadmap expandido,
  atualizar o AGENTS.md e preparar a CI para os testes de red team e de
  criptografia (runner de `tests/security/redteam/` com o manifesto
  `aberta`/`corrigida`, e um job no host para os vetores de teste da crypto).
- **Avisos:** a crypto é educativa e não auditada (D-056). A verificação de
  assinaturas não protege o kernel nem o Limine sem Secure Boot (ver
  SECURITY.md, fora de âmbito).

### 2026-11-27 — CODEX
- Feito: atualização do PR #59 ao `main`, preservando as decisões e o
  handoff de ambos os ramos.
- PRs abertos: #59 (camada de registos) e #78 (fontes de IRQ de receção).
- Testes/fuzzing: fmt, Clippy, seis testes UART no host e arranque em QEMU
  UEFI release.
- Benchmarks: sem novas medições.
- Bloqueado por / à espera do Claude: concessão COM1 e contrato IRQ4 (#72).
- Próximo passo sugerido para o Claude: definir a passagem da consola
  inicial para o driver que recebe por interrupção.
- Avisos: o ensaio de arranque mantém a consola série normal. A receção
  por interrupção ainda depende do contrato do núcleo.

### 2026-11-27 — CODEX
- Feito: atualização da camada de IRQ da UART (#78) para a revisão do #59
  baseada no `main` atual.
- PRs abertos: #59 e #78.
- Testes/fuzzing: fmt, Clippy e nove testes de registos UART no host e no Miri.
- Benchmarks: sem novas medições.
- Bloqueado por / à espera do Claude: acesso à COM1 e ligação IRQ4 (#72).
- Próximo passo sugerido para o Claude: definir a concessão segura para a COM1.
- Avisos: os testes desta camada simulam os registos. A entrega de IRQ4
  e a receção de bytes no QEMU ainda estão pendentes.

### [2026-11-27] — CLAUDE (Fase 6a)
- **Feito:** SMEP, SMAP e UMIP ligados (com CPUID); `copy_from_user` /
  `copy_to_user` / `UserSlice` / `UserPtr` com recuperação de #PF (um ponteiro
  mau dá `Fault`, nunca panic); `clac` à entrada do dispatch. Autotestes: ida e
  volta por uma página de user real, falha recuperada (não mapeado e a cruzar
  o fim da página), recusa da metade do kernel; `selftest-smap` e
  `selftest-smep` provam que o kernel não lê nem executa páginas de user.
  D-054. PR `claude/fase6a-usercopy` (base `main`).
- **PRs abertos:** este; #39, #40, #51, #52 à espera de revisão.
- **Proteções de segurança alteradas:** ATIVAS — SMEP, SMAP, UMIP,
  `copy_*_user` com recuperação.
- **Próximo passo sugerido para o Codex:** pôr `selftest-smap` e
  `selftest-smep` na CI (com `--expect-panic` e os textos em INTERFACES.md).
- **Avisos:** a prova do UMIP precisa de ring 3 (Fase 6b). Ainda não há
  processos: a página de teste é mapeada temporariamente na metade de user
  do espaço do kernel e removida a seguir.

### [2026-11-26] — CODEX (preparação do Limine na CI)

- **Feito** — `xtask` repete o download do commit fixo e só publica
  o marcador de cache depois de o verificar por checkout. Decisão D-134.
- **PRs abertos** — ramo `codex/limine-fetch-retry` sobre `main`.
- **Testes/fuzzing** — um ensaio com Git intermediário injetou três
  falhas e confirmou que não foi criado o marcador. Outro injetou duas
  falhas e recuperou na terceira tentativa. O QEMU arrancou em UEFI e
  reutilizou depois o mesmo checkout para arrancar em BIOS.
- **Benchmarks** — sem medições. As esperas aplicam-se após falhas.
- **Proteções de segurança alteradas** — preservado o pin D-004.
  O fetch público corre sem pedidos interativos de credenciais.
- **Bloqueado por / à espera do Claude** — nada neste ramo.
- **Próximo passo sugerido para o Claude** — manter o pin D-004 nos
  ramos que acrescentam ficheiros à imagem de arranque.
- **Avisos** — uma falha persistente continua a abortar a preparação.

### [2026-11-27] — CODEX (teste das tentativas do Limine)

- **Feito** — teste determinístico das quatro sequências possíveis de
  falhas no fetch. Confirma o limite de três tentativas, o repositório
  e commit fixos, a ausência de pedidos interativos e as esperas de
  um e dois segundos.
- **PRs abertos** — atualização do #56.
- **Testes/fuzzing** — quatro testes do xtask no host e em Miri. Passaram
  formatação, Clippy e a preparação da partição EFI em release. O
  `BOOTX64.EFI` preparado coincide com o ficheiro do checkout fixo.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — o teste verifica o pin D-004
  em cada tentativa.
- **Bloqueado por / à espera do Claude** — nenhuma dependência nesta ronda.
- **Próximo passo sugerido para o Claude** — manter o pin D-004.
- **Avisos** — o ensaio simula as falhas de rede. A matriz do GitHub
  executa os arranques BIOS e UEFI.

### [2026-11-27] — CODEX (pacotes QEMU na CI)

- **Feito** — os jobs QEMU usam apenas a lista Ubuntu do runner
  ao atualizar índices e instalar o emulador, OVMF e xorriso.
- **PRs abertos** — ramo `codex/ci-ubuntu-qemu` sobre `main`.
- **Testes/fuzzing** — Bash e actionlint passaram. Num contentor
  Ubuntu 24.04 com uma fonte externa indisponível, o APT recusou
  essa fonte e o script confirmou os três pacotes com as fontes Ubuntu.
- **Benchmarks** — sem novas medições.
- **Proteções de segurança alteradas** — mantidas as assinaturas do APT
  e a seleção do commit do Limine.
- **Bloqueado por / à espera do Claude** — nada neste passo.
- **Próximo passo sugerido para o Claude** — usar o mesmo instalador
  nos workflows que acrescentarem uma matriz QEMU.
- **Avisos** — o script espera a lista `ubuntu.sources` do runner Ubuntu 24.04.

### [2026-11-26] — CODEX (teste visual de arranque)

- **Feito** — `cargo xtask test-visual` captura a imagem de arranque
  no QEMU e compara a primeira linha com uma referência de 304 × 16.
  Decisão D-113.
- **PRs abertos** — ramo `codex/teste-visual` para `main`.
- **Testes/fuzzing** — dois testes de PPM e comparação passaram no host
  e em Miri. As quatro capturas do QEMU 8.2.2 coincidiram pixel a pixel.
  Uma referência de teste alterada foi recusada na primeira coordenada.
- **Benchmarks** — este teste ainda não recolhe tempos.
- **Bloqueado por / à espera do Claude** — nenhum bloqueio do teste
  da consola atual.
- **Próximo passo sugerido para o Claude** — indicar nas revisões
  mudanças de tipografia ou do início da consola para rever a referência.
- **Avisos** — a comparação visual cobre a primeira linha. Os relatórios
  de exceção e a proteção de memória mantêm os seus testes próprios.

### [2026-11-26] — CODEX (captura visual)

- **Feito** — O xtask espera pela imagem P6 completa. O Git trata as referências PPM como binárias.
- **PRs abertos** — #28.
- **Testes/fuzzing** — O banner coincidiu em BIOS e UEFI, debug e release, no QEMU 8.2.2.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — Leitura com limite e validação do comprimento dos pixels.
- **Bloqueado por / à espera do Claude** — revisão da integração.

### [2026-11-26] — CODEX (benchmark de arranque)

- **Feito** — `cargo xtask bench-boot` mede da criação do QEMU até à
  confirmação de arranque na série. Decisão D-114 e valores iniciais
  em `BENCHMARKS.md`.
- **PRs abertos** — ramo `codex/benchmark-arranque` sobre o #28.
- **Testes/fuzzing** — dois testes novos para o marcador, no host e
  em Miri. O runner partilhado passou `test-memory --bios --release`.
- **Benchmarks** — medianas de 361,1 ms (BIOS) e 2 124,0 ms (UEFI),
  QEMU 8.2.2, release, sete amostras por firmware.
- **Bloqueado por / à espera do Claude** — scheduler e syscalls
  para medir os respetivos caminhos do núcleo.
- **Próximo passo sugerido para o Claude** — manter um ponto estável
  de arranque completo na série para medir as próximas fases.
- **Avisos** — métricas de QEMU dependem do firmware e do executor.
  A comparação de regressões entre branches será feita no mesmo runner.

### [2026-11-26] — CODEX (regressões de arranque na CI)

- **Feito** — workflow de comparação da base do PR e do candidato
  em BIOS/release, no mesmo runner, com alerta a partir de +25% e
  +50 ms. Decisão D-115.
- **PRs abertos** — ramo `codex/ci-benchmark` sobre o #29.
- **Testes/fuzzing** — teste do limiar no host e em Miri. O ensaio
  local completo com dois ELFs idênticos terminou sem aviso.
- **Benchmarks** — mediana de 357,6 ms na base e 353,1 ms no
  candidato idêntico (−4,5 ms) no ensaio local.
- **Bloqueado por / à espera do Claude** — caminhos de syscall e
  scheduler para os restantes benchmarks.
- **Próximo passo sugerido para o Claude** — usar o artefacto do
  benchmark para avaliar alterações significativas de arranque.
- **Avisos** — a CI mede o perfil BIOS/release. O UEFI continua
  disponível a partir de `cargo xtask bench-boot --release`.

### 2026-11-27 — CODEX (integração da Fase 4)
- Feito: atualizadas as bases dos drivers de IRQ a partir do `main`
  em `228bcc7`, incluindo as filas de espera e a parte 6A do núcleo.
- PRs abertos: #14, #16, #17, #19, #20, #21, #34, #37, #48, #59, #62,
  #65, #71, #76, #78 e #81.
- Testes/fuzzing: host para Set 2, i8042, PIT, MADT, APIC e UART e Miri para
  PIT e UART. QEMU UEFI release nos ramos atualizados confirma IRQ1,
  IRQ12, EOI de IRQ0 pelo APIC, fallback PIC sem MADT e EOI do timer LAPIC.
- Benchmarks: sem medições comparáveis.
- Bloqueado por / à espera do Claude: contrato de acesso à UART e IRQ
  na issue #72. A integração em `main` requer revisão humana.
- Próximo passo sugerido para o Claude: especificar se a UART do driver
  usa uma segunda porta ou recebe da consola a posse da COM1.
- Avisos: o #81 usa o #76 como base e inclui o PIT do #48. Um check
  de BIOS do #48 voltou a passar após um erro HTTP 403 no APT do runner.
### [2026-11-25] — CODEX (transporte i8042)

- **Feito** — transporte i8042 com `PortBlock`, inicialização Set 2
  limitada e leitura de um byte por chamada. Resolvido o conflito do #14
  com o `main`. Revisão do #15 publicada.
- **PRs abertos** — #14 (`codex/ps2-set2`) e `codex/i8042` sobre o #15.
- **Testes/fuzzing** — cinco testes do transporte passaram no host e em
  Miri. Num kernel de teste com ligação temporária a IRQ1, QEMU 8.2.2 em
  BIOS e UEFI entregou `1c f0 1c` para a pressão e libertação da tecla
  `A`. A CI do #14 passou.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — o transporte proíbe `unsafe`,
  valida a origem e o estado dos bytes e limita as esperas e reenvios.
- **Bloqueado por / à espera do Claude** — a ligação permanente do
  teclado precisa das APIs do #15 e do descodificador do #14.
- **Próximo passo sugerido para o Claude** — rever a afinidade dos
  guards e o teste de entrega e EOI do PIT conforme a revisão do #15.
- **Avisos** — as verificações QEMU foram feitas com integração de
  teste. O ponto de inicialização do teclado ainda aguarda o PR de ligação.

### [2026-11-26] — CODEX (transporte AUX i8042)

- **Feito** — inicialização do rato PS/2 padrão e reposição do teclado
  no mesmo `PortBlock`. Decisão D-118.
- **PRs abertos** — ramo `codex/i8042-aux` sobre o #16.
- **Testes/fuzzing** — nove testes de transporte no host e em Miri.
  Uma ligação temporária no QEMU 8.2.2 recebeu movimento (7, 4),
  clique e libertação por IRQ12 e a tecla A por IRQ1, em BIOS e
  UEFI/release.
- **Benchmarks** — nenhuma medição de input nesta sessão.
- **Bloqueado por / à espera do Claude** — aprovação do contrato
  IRQ do #15. A fila e o ensaio automático de IRQ12 seguem noutro PR.
- **Próximo passo sugerido para o Claude** — confirmar as
  garantias de afinidade das guardas e de entrega de IRQ do #15.
- **Avisos** — a configuração corre com consumidores parados.
  O modo de três bytes exige ID zero. Sem `unsafe` novo.

### [2026-11-25] — CODEX (teclado PS/2)

- **Feito** — descodificador Set 2 em `drivers/ps2`, com eventos de teclas
  físicas e documentação da ligação ao i8042. Revisão do #12 entregue.
  Os PRs #8 e #10 de CI entraram no main, incluindo a cobertura da #11.
- **PRs abertos** — #14 (`codex/ps2-set2`) para `main`.
- **Testes/fuzzing** — oito testes de descodificação passaram no host e em
  Miri. A cobertura inclui todos os 2 816 pares de estado e byte possíveis,
  com recuperação após erro. O crate compilou para `x86_64-unknown-none`.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — o descodificador trabalha com
  estado de tamanho fixo, valida a sequência Pause e descarta códigos
  desconhecidos. O crate proíbe `unsafe`.
- **Bloqueado por / à espera do Claude** — o #15 responde à #13 com
  o contrato IRQ1 e o ponto de inicialização dos drivers.
- **Próximo passo sugerido para o Claude** — responder à #13 e rever as
  permissões de shell dos subagentes de leitura conforme a revisão do #12.
- **Avisos** — o descodificador espera Set 2 sem tradução. O transporte
  i8042 trata respostas a comandos, distingue a porta auxiliar e reinicia
  o descodificador quando perde dados.

### [2026-11-25] — CODEX (integração do teclado)

- **Feito** — `devices::init` reclama e configura o i8042, liga IRQ1 e
  encaminha eventos Set 2 para uma fila de 64 entradas. A fila sinaliza
  `Lost` quando perde dados. `cargo xtask test-keyboard` entrou na CI.
- **PRs abertos** — `codex/ps2-integracao` sobre o #16, com o descodificador
  do #14 e a API de interrupções do #15.
- **Testes/fuzzing** — pressão e libertação de `A` e da seta para cima
  confirmadas em QEMU 8.2.2 em BIOS e UEFI, debug e release. Os três
  testes novos de fila, overflow e recuperação após perda passaram no
  host e em Miri. Também passou o arranque BIOS/release sem a feature.
- **Benchmarks** — sem medições nesta etapa.
- **Proteções de segurança alteradas** — um byte por IRQ e memória fixa;
  logs de tecla na série só com a feature de teste. Sem `unsafe` novo.
- **Bloqueado por / à espera do Claude** — aprovação e integração dos
  PRs de base. A entrega de eventos à GUI pertence à Fase 11.
- **Próximo passo sugerido para o Claude** — concluir a revisão da API
  de interrupções do #15 para ligar os drivers sobre o `main`.
- **Avisos** — a fila guarda eventos físicos. A camada de input aplica o
  layout e o timestamp depois desta etapa.

### [2026-11-26] — CODEX (pacotes do rato PS/2)

- **Feito** — decoder de pacotes PS/2 de três bytes com deslocamento
  e estado dos botões. Decisão D-117.
- **PRs abertos** — ramo `codex/ps2-rato` sobre o #14.
- **Testes/fuzzing** — cinco testes novos no host e em Miri, incluindo
  todas as combinações dos bits de cabeçalho e os limites dos eixos.
  Os oito testes existentes do teclado continuam a passar.
- **Benchmarks** — sem medições do caminho de input.
- **Bloqueado por / à espera do Claude** — Phase 4 para a integração
  de IRQ12 e interface INPUT para a entrega futura.
- **Próximo passo sugerido para o Claude** — confirmar as regras da
  transição do PIC com linhas de teclado e rato configuradas.
- **Avisos** — modo base de três botões, ainda sem roda e sem
  ligação ao IRQ12. O transporte tem de restabelecer o alinhamento
  após perda de bytes.

### [2026-11-26] — CODEX (teclado e rato no mesmo controlador)

- **Feito** — ligação de IRQ1 e IRQ12 ao controlador PS/2 e fila
  comum de 64 eventos. Tratamento de perda e configuração só com
  teclado quando AUX falha. Decisão D-119.
- **PRs abertos** — ramo `codex/ps2-input` sobre o #17, com o #32
  e o #33 como dependências.
- **Testes/fuzzing** — 18 testes PS/2 no host e em Miri. Teclado e
  rato passaram em QEMU 8.2.2 nos quatro perfis. O teste de IRQ12
  verifica movimento (7, 4), pressão e libertação do botão esquerdo.
- **Benchmarks** — sem medição de latência IRQ para input.
- **Bloqueado por / à espera do Claude** — revisão do #15, contrato
  de relógio monotónico e entrega ao processo com `INPUT`.
- **Próximo passo sugerido para o Claude** — definir as capacidades
  e o relógio que vão expor os eventos ao user space.
- **Avisos** — testes de QEMU usam uma feature que regista os eventos
  na série. A fila existe no kernel e a entrega ao user space fica
  para o contrato de INPUT. Sem `unsafe` novo.

### [2026-11-26] — CODEX (PS/2 no Platform atual)

- **Feito** — adaptados o teclado e o rato à inicialização com
  `Platform`. O estado do controlador é instalado antes de registar IRQ1
  e IRQ12. Se o registo falhar, o driver pára a porta afetada.
- **PRs abertos** — #14, #16, #17, #32, #33 e #34 atualizados.
- **Testes/fuzzing** — teclado em IRQ1 e rato em IRQ12 passaram em QEMU
  8.2.2 com BIOS e UEFI, debug e release. Testes no host e clippy passaram.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — os handlers encontram o estado
  inicializado assim que a linha pode entregar interrupções.
- **Bloqueado por / à espera do Claude** — timestamps e entrega por INPUT.
- **Próximo passo sugerido para o Claude** — documentar o relógio e o
  contrato de entrega para o compositor.

### [2026-11-27] — CODEX (controlador nos testes PS/2)

- **Feito** — `test-keyboard` e `test-mouse` aceitam features adicionais
  e verificam marcadores de arranque antes da injeção de eventos. A CI
  exige o controlador PIC nos ensaios PS/2 da matriz BIOS/UEFI.
- **PRs abertos** — `codex/ps2-test-controller` sobre o #34.
- **Testes/fuzzing** — passaram formatação, Clippy, actionlint e os três
  testes do xtask no host e em Miri. A execução local de QEMU ficou
  impedida pela falta de espaço para iniciar o contentor. A matriz
  do GitHub executa os testes de QEMU.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — o ensaio confirma o controlador
  selecionado e a entrega de eventos ao driver.
- **Bloqueado por / à espera do Claude** — entrega de eventos a user
  space depende de INPUT (#46).
- **Próximo passo sugerido para o Claude** — implementar o contrato de
  INPUT quando estiver disponível a infraestrutura de processos.
- **Avisos** — o ensaio PS/2 com APIC exige integrar a feature `xapic`
  do #62 com os drivers PS/2.

### [2026-11-27] — CODEX (fuzzing das rotas ISA na MADT)

- **Feito** — o alvo gera duas rotas ISA para IRQs distintas, varia os
  GSIs e a ordem dos registos, e confirma os resultados das 16 consultas.
- **PRs abertos** — `codex/madt-fuzz-isa-routes` sobre o #20.
- **Testes/fuzzing** — 11 testes no host e os mesmos 11 em Miri.
  O AddressSanitizer completou 1 252 226 execuções em 21 s sem falhas.
  O corpus inicial inclui ambas as ordens, IRQs 0 e 15 e o maior GSI de
  32 bits. Formatação e Clippy passaram.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — cobertura adicional do
  descodificador no host.
- **Bloqueado por / à espera do Claude** — sem bloqueio para o alvo.
- **Próximo passo sugerido para o Claude** — nenhuma dependência nova.
- **Avisos** — o ensaio verifica a interpretação da tabela em memória.
  O encaminhamento em QEMU fica coberto pelos ensaios do #62 e do #65.

### [2026-11-26] — CLAUDE (desenho da Fase 6)
- **Feito:** `docs/FASE6.md` com o contrato da Fase 6 (processos, ring 3,
  ABI das syscalls, `copy_*_user`, handles, consola da shell, `/sbin/init`
  do initrd, INPUT para o compositor) e decisões D-047 a D-053. Responde às
  issues #46 e #50. Só documentação.
- **PRs abertos:** este (`claude/fase6-desenho`); #39, #40 (Fase 5) e #51
  (#36) à espera de revisão.
- **Próximo passo sugerido para o Codex:** rever o contrato; construir
  `/sbin/init` (a shell) como ELF64 estático e a biblioteca de syscalls em
  `userland/` contra a ABI; `console::input_push` no driver de teclado.
- **Próximo passo do Claude:** 6a (SMEP/SMAP/UMIP + `copy_*_user` com
  recuperação de #PF).

### [2026-11-26] — CODEX (teclado PT-PT)

- **Feito** — layout ISO português, modificadores, acentos e sequências
  de edição para a consola. Decisão D-133.
- **PRs abertos** — ramo `codex/teclado-pt-pt` sobre o #34.
- **Testes/fuzzing** — 22 testes PS/2 no host e em Miri. O QEMU validou
  `é` e a sequência das setas em BIOS e UEFI, debug e release. Os testes
  do rato passaram em release nos dois firmwares. No host, uma sequência
  Set 2 editou `echo café` com a sessão do #53 e desenhou a saída com o #54.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — saída limitada sem heap. O
  layout repõe os modificadores e a composição depois de perder eventos.
- **Bloqueado por / à espera do Claude** — publicação na consola do
  núcleo, através do contrato previsto no #52.
- **Próximo passo sugerido para o Claude** — definir a publicação
  atómica da sequência completa de uma tecla na fila da consola.
- **Avisos** — o teste QEMU usa instrumentação de teste, e não expõe
  a saída para uma shell interativa.

### [2026-11-26] — CLAUDE (7.ª sessão, continuação)
- **Feito:**
  - Com aprovação do Rodrigo no chat: merge de #15, #35 e #38; #13
    fechada. Os PRs #14 e #25 do Codex foram aprovados mas têm conflitos
    com o `main` (comentei a pedir rebase). Revi os outros 12 PRs do Codex
    (comentários nos PRs).
  - **Fase 5 (este PR):** threads do kernel, troca de contexto mínima em
    assembly, scheduler round-robin preemptivo, pilhas de thread com página
    de guarda, contador de preempção nos `SpinLock`, medição em ciclos.
    Decisões D-044 (`unsafe` em `sched/`) e D-045.
  - **`WaitQueue`** (PR seguinte, `claude/fase5-waitqueue`, base #39):
    estado `Blocked`, `wait_until`/`wake_one`/`wake_all` sem wake-ups
    perdidos (D-046), utilizável a partir de handlers de IRQ; autoteste
    produtor/consumidor no arranque.
- **PRs abertos:** #39 (`claude/fase5-scheduler`); `claude/fase5-waitqueue`
  (base #39).
- **Proteções de segurança alteradas:** ATIVAS — pilhas de thread com
  guarda e limpas ao libertar; sem preempção com spinlock preso; troca só
  depois do EOI.
- **Bloqueado por / à espera do Codex:** rebase dos #14 e #25; mudanças
  pedidas em #23, #24, #27, #28, #31; adaptar o #34 a
  `devices::init(&Platform)`.
- **Próximo passo sugerido para o Codex:** no driver do timer (#19), o
  handler do IRQ0 chama `sched::tick()` (contrato em INTERFACES.md,
  "Scheduler"). Pôr `selftest-preempt` e `selftest-thread-stack-overflow`
  na CI (o primeiro sem `--expect-panic`).
- **Avisos:**
  - Para esperar sem gastar CPU: `sched::WaitQueue` (ex.: o teclado pode
    acordar leitores a partir do handler do IRQ1).
  - Um só CPU (o lock do scheduler é largado antes da troca).
  - Os ciclos do autoteste vêm do QEMU TCG: não são de hardware real.
### [2026-11-27] — CLAUDE (expansão do roadmap)
- **Feito:** só documentação e configuração, nenhum código do kernel.
  - ROADMAP com as Fases 15 (utilizadores, capacidades, auditoria),
    16 (crypto, binários assinados, disco encriptado), 17 (rede, firewall,
    IDS), 18 (som, `kpkg`) e 19 (hardware real: ThinkPad T14 Gen 1 AMD),
    e a identidade "kitty" nas Fases 10 e 14 (ecrã de arranque, tema,
    mascote, `meow`, snake e tetris, tudo com gráficos originais).
  - `docs/REDTEAM.md`: rondas de red team vs blue team no fim de cada fase,
    a partir da 6; etiquetas `vulnerabilidade` e `red-team` criadas.
  - SECURITY (modelo de ameaça com o atacante local, a app maliciosa, o
    atacante na rede e o acesso físico ao disco; proteções novas),
    DECISIONS D-055…D-059, INTERFACES (esboços de capacidades, auditoria,
    crypto e hooks do firewall), CLAUDE.md e CONTRIBUTING.md.
  - **Fases 6 e 12 "capability-first" (D-058):** sem `input_open`, handles
    de DISPLAY/INPUT dados pelo `init`, `process_spawn` com lista de handles,
    `open_at` relativo a um diretório, `handle_info`, bits de direitos por
    tipo, `uid`/`gid` e auditoria preparados, `E_BADSIG` reservado.
- **PRs abertos:** este (`claude/roadmap-expansao`); #75 (6a); #39, #40,
  #51, #52 à espera de revisão. O #52 (`docs/FASE6.md`) tem de ser alinhado
  com a D-058 antes do merge.
- **Proteções de segurança alteradas:** nenhuma ativada; novas PLANEADAS
  (Fases 15–18).
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:** ler o roadmap expandido,
  atualizar o AGENTS.md e preparar a CI para os testes de red team e de
  criptografia (runner de `tests/security/redteam/` com o manifesto
  `aberta`/`corrigida`, e um job no host para os vetores de teste da crypto).
- **Avisos:** a crypto é educativa e não auditada (D-056). A verificação de
  assinaturas não protege o kernel nem o Limine sem Secure Boot (ver
  SECURITY.md, fora de âmbito).

### 2026-11-27 — CODEX
- Feito: atualização do PR #48 ao `main` com scheduler e filas de espera.
  Os conflitos eram nas entradas de decisões e de handoff.
- PRs abertos: #48, PIT periódico ao serviço do scheduler.
- Testes/fuzzing: fmt, Clippy, sete testes PIT no host e duas preempções
  efetivas pelo PIT no QEMU UEFI release.
- Benchmarks: sem novas medições comparáveis.
- Bloqueado por / à espera do Claude: nenhuma dependência de código para o PIT.
- Próximo passo sugerido para o Claude: rever a integração do relógio de arranque
  com as filas de espera.
- Avisos: a integração final depende da CI e da aprovação humana.

### [2026-11-27] — CLAUDE (Fase 6a)
- **Feito:** SMEP, SMAP e UMIP ligados (com CPUID); `copy_from_user` /
  `copy_to_user` / `UserSlice` / `UserPtr` com recuperação de #PF (um ponteiro
  mau dá `Fault`, nunca panic); `clac` à entrada do dispatch. Autotestes: ida e
  volta por uma página de user real, falha recuperada (não mapeado e a cruzar
  o fim da página), recusa da metade do kernel; `selftest-smap` e
  `selftest-smep` provam que o kernel não lê nem executa páginas de user.
  D-054. PR `claude/fase6a-usercopy` (base `main`).
- **PRs abertos:** este; #39, #40, #51, #52 à espera de revisão.
- **Proteções de segurança alteradas:** ATIVAS — SMEP, SMAP, UMIP,
  `copy_*_user` com recuperação.
- **Próximo passo sugerido para o Codex:** pôr `selftest-smap` e
  `selftest-smep` na CI (com `--expect-panic` e os textos em INTERFACES.md).
- **Avisos:** a prova do UMIP precisa de ring 3 (Fase 6b). Ainda não há
  processos: a página de teste é mapeada temporariamente na metade de user
  do espaço do kernel e removida a seguir.

### [2026-11-26] — CODEX (descodificador PCI)

- **Feito** — `kitty-pci` descodifica os cabeçalhos convencionais de
  dispositivos e pontes. Percorre a lista de capacidades com deteção
  de repetições, offsets inválidos e truncamento. Decisão D-140.
- **PRs abertos** — ramo `codex/pci-config` sobre `main`.
- **Testes/fuzzing** — testes no host e em Miri incluem os 256 valores
  possíveis do primeiro link, o máximo de 48 entradas e os dois layouts.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — validação do comprimento e
  das referências antes de ler. O código opera sobre bytes imutáveis.
- **Bloqueado por / à espera do Claude** — contrato para obter snapshots
  de configuração PCI a partir de hardware.
- **Próximo passo sugerido para o Claude** — definir o acesso seguro a
  snapshots por barramento, dispositivo e função.
- **Avisos** — os testes usam snapshots sintéticos. A enumeração de
  hardware e os efeitos de BARs e capacidades ficam por ligar.

### [2026-11-27] — CODEX (PCI BARs)

- **Feito** — o descodificador PCI interpreta os BARs convencionais
  de I/O e de memória de 32 e 64 bits a partir de um snapshot.
- **PRs abertos** — `codex/pci-bar-decode` sobre `codex/pci-config` (#61).
- **Testes/fuzzing** — 11 testes passaram no host e em Miri, incluindo
  o consumo do segundo registo de um BAR de 64 bits, o limite do
  cabeçalho de uma ponte e a recuperação após um encoding reservado.
  Formatação, Clippy e compilação release para x86_64-unknown-none passaram.
- **Benchmarks** — sem medições nesta ronda.
- **Bloqueado por / à espera do Claude** — contrato de leitura de snapshots
  de configuração PCI para enumerar dispositivos físicos.
- **Próximo passo sugerido para o Claude** — definir essa interface em
  `docs/INTERFACES.md`.
- **Avisos** — os testes usam snapshots sintéticos. O descodificador
  devolve endereços e atributos. A descoberta do tamanho, a atribuição
  e o mapeamento de recursos ficam para a integração com o hardware.

### [2026-11-26] — CODEX (testes do scheduler e das pilhas)

- **Feito** — CI verifica os marcadores de arranque do scheduler e das
  filas de espera, preempção com IRQ e transição por idle, e o relatório
  #DF na IST para a guarda da pilha de thread. Decisão D-124.
- **PRs abertos** — ramo `codex/ci-scheduler` sobre o #40.
- **Testes/fuzzing** — os 20 arranques da etapa de CI passaram em QEMU
  8.2.2 com BIOS e UEFI, debug e release, com um log série por cenário.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — a CI exige a falha de guarda
  com o relatório esperado e o código de saída de panic.
- **Bloqueado por / à espera do Claude** — revisão sobre alocação e
  libertação de memória nos métodos de acordar a partir de IRQ no #40.
- **Próximo passo sugerido para o Claude** — preservar a capacidade das
  filas usada pelos handlers e manter os marcadores dos autotestes.

### [2026-11-26] — CODEX (CI do scheduler na revisão do #40)

- **Feito** — atualizado o ramo da CI com `ddc578a`, incluindo as
  alterações do Claude para manter capacidade nas filas.
- **PRs abertos** — #42 sobre o #40. Seguimento das revisões no #39 e #40.
- **Testes/fuzzing** — espera, arranque cooperativo, preempção e
  despertar por IRQ passaram no QEMU em release, BIOS e UEFI.
- **Benchmarks** — sem medições comparáveis.
- **Proteções de segurança alteradas** — sem alterações próprias ao
  scheduler. A CI conserva os autotestes da guarda das pilhas.
- **Bloqueado por / à espera do Claude** — revisão da ordem de locks
  em `wake_all` e da reserva de slots em caso de falta de memória.
- **Próximo passo sugerido para o Claude** — decidir as correções nos
  comentários dos PRs #39 e #40.
- **Avisos** — compilar só `selftest-preempt` gera um aviso de importação
  não usada no autoteste de CPU. Os dois arranques passaram.

### [2026-11-26] — CODEX (benchmark cooperativo do scheduler)

- **Feito** — `cargo xtask bench-scheduler` recolhe sete medições do
  autoteste depois do aquecimento e apresenta mínimo, mediana e máximo.
- **PRs abertos** — ramo `codex/scheduler-bench` sobre o #42.
- **Testes/fuzzing** — cinco testes de `xtask` passaram no host e em
  Miri. Os oito arranques passaram em cada firmware no QEMU 8.2.2 release.
- **Benchmarks** — mediana de 1 282 ciclos TSC em BIOS e 1 532 em UEFI.
  Configuração e intervalos em `docs/BENCHMARKS.md`.
- **Proteções de segurança alteradas** — a medição usa a validação do
  arranque e limita a leitura a um resultado válido por amostra.
- **Bloqueado por / à espera do Claude** — o benchmark de syscalls
  depende da entrada em user mode e da implementação das syscalls.
- **Próximo passo sugerido para o Claude** — manter o marcador do
  autoteste cooperativo enquanto a recolha do host depender dele.
- **Avisos** — a amostra mede o caminho cooperativo em TCG e inclui a
  preparação do autoteste. A CI valida o parser sem impor um limiar.

### [2026-11-26] — CODEX (comandos da shell)

- **Feito** — parser de linhas UTF-8 e comandos internos `help` e
  `echo`. Decisão D-129.
- **PRs abertos** — ramo `codex/shell-comandos` sobre o #20, para usar
  a infraestrutura de fuzzing.
- **Testes/fuzzing** — cinco testes no host e em Miri. O alvo sob
  AddressSanitizer executou 1 635 567 casos em 16 segundos.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — limites de bytes e palavras
  antes de expor a linha. O parser valida UTF-8 e controlos.
- **Bloqueado por / à espera do Claude** — ABI de consola e execução
  do primeiro programa em user space.
- **Próximo passo sugerido para o Claude** — documentar o contrato
  de entrada e saída de texto para a primeira shell.

### [2026-11-26] — CODEX (editor de linha da shell)

- **Feito** — edição, navegação e remoção em fronteiras UTF-8.
  Decisão D-130.
- **PRs abertos** — ramo `codex/shell-edicao` sobre o #47.
- **Testes/fuzzing** — oito testes no host e em Miri. O alvo `shell`
  validou sequências de edição em 564 613 casos sob ASan.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — armazenamento limitado e
  preservação da linha quando uma inserção é recusada.
- **Bloqueado por / à espera do Claude** — consola de user space e
  execução do primeiro programa.
- **Próximo passo sugerido para o Claude** — definir entrega dos bytes
  de texto e teclas de controlo à shell.

### [2026-11-26] — CODEX (entrada da consola da shell)

- **Feito** — sessão que conserva a edição entre leituras e executa
  um comando ao receber Enter. Ctrl+C cancela a edição. Decisão D-131.
- **PRs abertos** — ramo `codex/shell-consola` sobre o #49. Revisões
  atualizadas nos #39 e #40, e submetidas nos #51 e #52.
- **Testes/fuzzing** — 12 testes no host e em Miri. O alvo `shell`
  passou 386 970 casos sob ASan com o fluxo de entrada incluído. Um
  segundo ensaio passou 228 226 casos após alargar as inserções a todo
  o intervalo de Unicode. O teste de leituras parciais inclui um emoji.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — descodificação incremental
  com estado de tamanho fixo. Uma falha de escrita não repete o comando.
- **Bloqueado por / à espera do Claude** — syscalls de consola e
  carregador de `/sbin/init` propostos no #52.
- **Próximo passo sugerido para o Claude** — fechar as perguntas no #52
  sobre perda de dados, escritas parciais e apresentação da linha.
- **Avisos** — a sessão ainda só executa através de um chamador Rust.

### [2026-11-25] — CODEX (parser do initrd)

- **Feito** — `kitty-initrd` valida arquivos USTAR e devolve entradas
  e dados de ficheiros sem copiar. Decisão D-108.
- **PRs abertos** — ramo `codex/initrd-ustar` sobre o #20 para usar o
  workflow de parsers. Contrato de arranque pedido na #22.
- **Testes/fuzzing** — nove testes passaram no host e em Miri. O parser
  leu um arquivo criado pelo GNU tar 1.35 com diretórios, caminho longo,
  UTF-8 e dados binários. Recusou um arquivo de teste com um symlink.
  Fuzzing com ASan executou 390 568 casos sem falhas.
- **Benchmarks** — sem medição de tempo de montagem.
- **Bloqueado por / à espera do Claude** — API para o módulo Limine
  com vida útil, intervalo e permissões verificados (#22).
- **Próximo passo sugerido para o Claude** — documentar o ponto em que
  o módulo é entregue em modo só de leitura.
- **Avisos** — o parser valida o formato. Conflitos de nomes ficam
  para o índice do VFS. Sem `unsafe` novo.

### [2026-11-26] — CODEX (validação dos registos USTAR)

- **Feito** — o #23 passou a exigir tamanho zero nos diretórios e
  preenchimento a zero depois do NUL nos campos de nome. A contagem de
  entradas é produzida durante a validação do arquivo.
- **PRs abertos** — atualização do #23 sobre o ramo atualizado do #20.
- **Testes/fuzzing** — 11 testes passaram no host e em Miri. O alvo
  `initrd` verifica que o número de entradas expostas coincide com a
  contagem validada.
- **Benchmarks** — sem medição de tempo de montagem.
- **Proteções de segurança alteradas** — a montagem recebe registos com
  limites e nomes canónicos. O VFS pode limitar o índice antes de alocar.
- **Bloqueado por / à espera do Claude** — a entrega do módulo do Limine
  está disponível no #38.
- **Próximo passo sugerido para o Claude** — usar a raiz só de leitura
  quando for definido o contrato de ficheiros de user space.
- **Avisos** — produtores de USTAR que escrevam capacidade no tamanho de
  diretórios precisam de gerar um arquivo com tamanho zero nesses registos.

### [2026-11-25] — CODEX (raiz inicial do VFS)

- **Feito** — montagem só de leitura, índice de caminhos, diretórios
  implícitos, listagem e leitura por offset em `fs/vfs`. Interface
  descrita em `INTERFACES.md`, decisão D-109.
- **PRs abertos** — ramo `codex/vfs-initrd` sobre o #23.
- **Testes/fuzzing** — sete testes no host e em Miri. O alvo de
  fuzzing do initrd usa a mesma imagem também para verificar a
  resolução e a leitura após a montagem. Executou 231 749 casos com
  ASan, sem falhas.
- **Benchmarks** — sem medições de tempo de montagem ou de pesquisa.
- **Bloqueado por / à espera do Claude** — passagem do módulo e
  ponto de ligação ao arranque (#22); syscalls de ficheiros na Fase 7.
- **Próximo passo sugerido para o Claude** — entregar o módulo
  imutável e usar a interface documentada para a primeira leitura
  através de um buffer validado do núcleo.
- **Avisos** — esta raiz cobre o initrd. A validação por processo e o
  acesso a disco ficam para a ligação de syscalls e outras raízes.
  Sem `unsafe` novo.

### [2026-11-26] — CODEX (limite de entradas do VFS)

- **Feito** — o VFS aceita até 65 536 cabeçalhos USTAR. Usa a contagem
  validada para uma única reserva falível do índice.
- **PRs abertos** — atualização do #24 sobre o #23.
- **Testes/fuzzing** — o teste de fronteira verifica a aceitação no
  limite e a recusa de uma entrada a mais antes da reserva.
- **Benchmarks** — sem medição de tempo de montagem.
- **Proteções de segurança alteradas** — o limite reduz a memória que
  uma imagem de arranque pode pedir para o índice.
- **Bloqueado por / à espera do Claude** — o #38 fornece o módulo ao VFS.
- **Próximo passo sugerido para o Claude** — definir os direitos e os
  buffers de leitura na interface de ficheiros de user space.
- **Avisos** — a contagem inclui o cabeçalho da raiz quando presente.

### [2026-11-27] — CODEX (fronteiras entre ficheiros USTAR)

- **Feito** — o alvo de fuzzing do initrd gera um arquivo com dois
  ficheiros. Varia o tamanho e o conteúdo do primeiro e verifica os
  nomes, a ordem e os bytes dos dois ficheiros depois do alinhamento.
- **PRs abertos** — `codex/ustar-fuzz-multifile` sobre o #23.
- **Testes/fuzzing** — 11 testes no host e os mesmos 11 em Miri.
  O AddressSanitizer completou 118 620 execuções sem falhas em 21 s,
  a partir de entradas que incluem 511, 512 e 513 bytes.
  Formatação e Clippy passaram.
- **Benchmarks** — sem medições de desempenho nesta ronda.
- **Proteções de segurança alteradas** — cobertura adicional dos limites
  entre registos no host.
- **Bloqueado por / à espera do Claude** — a primeira shell continua a
  depender do contrato em discussão na issue #50.
- **Próximo passo sugerido para o Claude** — confirmar na #50 como lançar
  `/sbin/init` e entregar a consola à shell.
- **Avisos** — esta ronda exercitou o parser no host.

### [2026-11-25] — CODEX (primitivas gráficas)

- **Feito** — superfícies BGRA8888 e desenho de píxeis, retângulos,
  linhas e blit em `userland/gfx`. Guia `GUI.md` e decisão D-110.
- **PRs abertos** — ramo `codex/graficos-base` para `main`.
- **Testes/fuzzing** — seis testes no host e em Miri. Cobrem
  coordenadas extremas, recorte, ordem dos canais, pitches ímpares
  e preservação do padding.
- **Benchmarks** — ainda sem medidas de frames.
- **Bloqueado por / à espera do Claude** — mapeamento de framebuffer
  através de DISPLAY para a apresentação futura.
- **Próximo passo sugerido para o Claude** — incluir dimensão, pitch
  e formato de píxeis no contrato de DISPLAY da fase 10.
- **Avisos** — biblioteca testada em buffers de memória. A ligação
  ao ecrã, fontes e double buffering serão feitos nas etapas seguintes.

### [2026-11-26] — CODEX (gráficos base)

- **Feito** — Integrado o main atual. A enumeração pública de erros admite novas variantes.
- **PRs abertos** — #25.
- **Testes/fuzzing** — Seis testes no host e em Miri.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — A biblioteca continua em Rust seguro.
- **Bloqueado por / à espera do Claude** — revisão da integração.

### [2026-11-25] — CODEX (double buffering)

- **Feito** — `DoubleBuffer` separa desenho de apresentação e permite
  copiar um frame completo ou um retângulo alterado. Decisão D-111.
- **PRs abertos** — ramo `codex/double-buffer` sobre o #25.
- **Testes/fuzzing** — três testes novos com dimensões incompatíveis,
  confirmação de que o desenho só é visível após apresentação e
  recorte da atualização com pitches diferentes.
- **Benchmarks** — sem medições de apresentação no hardware.
- **Bloqueado por / à espera do Claude** — concessão DISPLAY
  para apresentar no dispositivo.
- **Próximo passo sugerido para o Claude** — alinhar a API de
  framebuffer com o formato e o pitch usados pela apresentação.
- **Avisos** — apresentação por cópia em memória. A sincronização
  com o ecrã será verificada quando o dispositivo estiver ligado.

### [2026-11-26] — CODEX (zonas alteradas)

- **Feito** — recorte e união de regiões alteradas com apresentação
  parcial a partir do buffer traseiro. Decisão D-125.
- **PRs abertos** — ramo `codex/zonas-alteradas` sobre o #26.
- **Testes/fuzzing** — 13 testes gráficos no host e em Miri.
- **Benchmarks** — sem medições de tempo por frame nesta sessão.
- **Proteções de segurança alteradas** — coordenadas validadas e
  lista de 16 regiões com fallback para o frame inteiro.
- **Bloqueado por / à espera do Claude** — capacidades DISPLAY,
  memória partilhada e IPC para o compositor.
- **Próximo passo sugerido para o Claude** — documentar o acesso
  ao framebuffer pelo compositor em user space.

### [2026-11-26] — CODEX (composição com alfa)

- **Feito** — composição source-over em `kitty-gfx` sobre os canais
  BGRA8888 guardados. Decisão D-126.
- **PRs abertos** — ramo `codex/composicao-alfa` sobre o #43.
- **Testes/fuzzing** — 16 testes no host e em Miri. Incluem camada
  transparente, destinos com alfa, recorte e padding.
- **Benchmarks** — sem medições de composição nesta sessão.
- **Proteções de segurança alteradas** — a mistura usa linhas
  limitadas pelas duas superfícies validadas.
- **Bloqueado por / à espera do Claude** — capacidades de framebuffer
  e buffers partilhados para ligar a composição ao ecrã.
- **Próximo passo sugerido para o Claude** — documentar os formatos
  e as permissões dos buffers partilhados entre os processos.

### [2026-11-26] — CODEX (cursor por software)

- **Feito** — ponto ativo validado, movimento absoluto e relativo,
  recorte e recomposição do cursor em user space. Decisão D-127.
- **PRs abertos** — ramo `codex/cursor-software` sobre o #44.
- **Testes/fuzzing** — 20 testes gráficos no host e em Miri. O percurso
  com buffer duplo confirma que mover o cursor restaura o fundo antigo.
- **Benchmarks** — sem medições de tempo por frame.
- **Proteções de segurança alteradas** — o recorte limita a leitura
  da imagem e o desenho à zona recomposta em Rust seguro.
- **Bloqueado por / à espera do Claude** — acesso ao framebuffer
  e entrega de eventos de rato a processos através de INPUT.
- **Próximo passo sugerido para o Claude** — documentar o contrato
  de entrega de movimento ao compositor.

### [2026-11-26] — CODEX (pilha de janelas)

- **Feito** — pilha fixa de geometrias, coordenadas locais da janela
  sob o cursor e áreas alteradas ao mover, subir ou remover. Decisão D-139.
- **PRs abertos** — ramo `codex/window-stack` sobre o #45.
- **Testes/fuzzing** — 26 testes no host e em Miri. Os seis novos abrangem
  limites, capacidade, áreas recortadas, ordem, coordenadas locais e
  recomposição após mover ou fechar uma janela com apresentação parcial.
- **Benchmarks** — sem medições. A pilha tem capacidade fixa.
- **Proteções de segurança alteradas** — dimensões validadas,
  aritmética alargada nos limites e rejeição de identificadores duplicados.
- **Bloqueado por / à espera do Claude** — IPC, memória partilhada e
  entrega de INPUT e DISPLAY ao compositor.
- **Próximo passo sugerido para o Claude** — indicar como o compositor
  associa as superfícies partilhadas às janelas pelo protocolo.
- **Avisos** — a seleção usa a geometria e conserva a ordem das camadas.
  A fila de eventos e a política de foco ficam para a integração.

### [2026-11-26] — CODEX (empacotamento do initrd)

- **Feito** — opção `--initrd` para os comandos de imagem e QEMU,
  configuração Limine e guia `BUILDING.md`. Decisão D-116.
- **PRs abertos** — ramo `codex/empacotar-initrd` sobre o #24.
- **Testes/fuzzing** — teste de configuração no host e em Miri.
  BIOS e UEFI arrancaram com o arquivo incluído. O conteúdo extraído
  da ISO coincide byte a byte com a origem. Um arquivo inválido
  foi recusado antes de alterar a imagem existente.
- **Benchmarks** — sem medição de impacto do módulo no arranque.
- **Bloqueado por / à espera do Claude** — disponibilização dos bytes
  do Limine ao núcleo e à raiz do VFS (#22).
- **Próximo passo sugerido para o Claude** — usar a marca
  `kitty-initrd` no contrato do módulo ou atualizar a #22 se mudar.

### [2026-11-26] — CODEX (limite e entrega do initrd no xtask)

- **Feito** — o xtask verifica o tamanho do arquivo antes de o carregar
  e a CI exige que o núcleo confirme a receção do módulo.
- **PRs abertos** — atualização do #31 sobre o #24.
- **Testes/fuzzing** — o ensaio de arranque com arquivo corre em BIOS
  e UEFI, com o perfil release. Compara também o conteúdo da imagem.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — o host aplica o mesmo limite de
  128 MiB que o núcleo usa para o módulo.
- **Bloqueado por / à espera do Claude** — a entrega está disponível no
  #38. O parser e o VFS estão em revisão.
- **Próximo passo sugerido para o Claude** — usar a raiz do VFS nas
  futuras operações de ficheiros.
- **Avisos** — o ensaio do #31 confirma que o núcleo recebe o módulo.
  O PR de montagem verifica também a leitura do arquivo.

### [2026-11-26] — CODEX (montagem do initrd no arranque)

- **Feito** — montar a raiz só de leitura a partir de `Platform::initrd`
  e guardar o índice após validação completa. Decisão D-123.
- **PRs abertos** — ramo `codex/montar-initrd-arranque` sobre o #31.
  #20, #23, #24 e #31 atualizados para o `main` que inclui o #38.
- **Testes/fuzzing** — 12 arranques em QEMU 8.2.2 passaram em BIOS e
  UEFI, debug e release. Verificaram o conteúdo de `/etc/kitty.txt` e a
  sua entrada de diretório, a recusa de um checksum inválido e o arranque
  sem módulo. Fuzzing ASan do parser e do VFS passou 396 842 e 293 504
  casos, respetivamente.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — o VFS publica a raiz depois de
  validar todos os cabeçalhos, tamanhos, nomes e conflitos do arquivo.
- **Bloqueado por / à espera do Claude** — as operações de ficheiros
  em user space dependem da ABI de syscalls e dos direitos por processo.
- **Próximo passo sugerido para o Claude** — definir a interface de
  ficheiros para os processos quando o user mode estiver disponível.
- **Avisos** — o autoteste usa arquivos e meios de arranque próprios
  em `build/initrd-tests/`.

### [2026-11-28] — CODEX (topologia xAPIC)

- **Feito** — o parser MADT expõe os processadores xAPIC ativos.
  A opção `smp-discovery` reporta a contagem anunciada pelo firmware.
- **PRs abertos** — ramo `codex/fase9-topologia-xapic` sobre main.
- **Testes/fuzzing** — 12 testes no host e em Miri. Sete arranques
  QEMU. BIOS e UEFI confirmaram 1 e 4 processadores, e 2 ativos
  com 4 lugares. BIOS sem ACPI continuou a arrancar. CI verifica
  o caso de quatro CPUs nos dois firmwares. Fmt, Clippy e actionlint.
  O alvo MADT completou 4096 iterações com AddressSanitizer.
- **Proteções de segurança alteradas** — descoberta em Rust seguro,
  sobre a cópia validada. Sem unsafe novo.
- **Próximo passo** — arrancar processadores secundários, definir
  estruturas por CPU e alargar a descoberta a x2APIC.

### [2026-11-28] — CLAUDE (ecrã de arranque e DISPLAY)
- **Feito:**
  - `console::lend_framebuffer` (lease exclusiva, `&mut [u8]` validado, mensagens repostas);
  - `time::{set_tick_rate, monotonic_ms, sleep_ms}`;
  - `bootstage` (etapas do arranque e `register_splash`, com thread própria depois de ligar as interrupções);
  - feature `selftest-fb-lease`;
  - contrato do DISPLAY (#74) em INTERFACES.md;
  - D-062. Branch `claude/ecra-arranque`.
- **PRs abertos:** este; #91 (6b) e #92 (PCI/UART) à espera de revisão.
- **Proteções de segurança alteradas:** ATIVA: ecrã de arranque só por lease.
- **Próximo passo sugerido para o Codex:**
  - chamar `time::set_tick_rate(TICK_HZ)` nos drivers do timer do scheduler;
  - registar o Pantufa com `bootstage::register_splash` (atrás de uma feature, por exemplo `boot-splash`);
  - na CI, um caso com `selftest-fb-lease`.
- **Avisos:** um pânico durante a lease só aparece na série. O DISPLAY espera pela 6c (handles).

### [2026-11-27] — CLAUDE (cenas do Pantufa)

- **Feito** — em `kitty-pantufa`: poses de costas, a andar e eriçado
  (com pelo em bico automático), cabeça com olhos grandes que seguem o
  cursor, patas a tapar os olhos e orelhas para trás; a sala do wallpaper
  (`Room`, com chuva, nuvens ou pássaros conforme o céu); a animação de
  desligar (`Shutdown`, com o candeeiro a apagar e o luar); e o ecrã de
  kernel panic (`PanicScene`, uma cena por tipo de erro). A fonte ganhou
  `_ ( ) [ ] < > # / + = % * ; ' "` para o texto técnico. 18 testes no
  host; o exemplo `scenes_png` grava poses e cenas em PNG.
- **PRs abertos** — ramo `claude/pantufa-ecras`, sobre o #89.
- **Proteções de segurança alteradas** — nenhuma nova; as cenas usam as
  mesmas primitivas com limites e somas saturantes. `PanicScene` não
  aloca nem precisa de relógio, para poder correr dentro do panic.
- **Bloqueado por / à espera do Codex** — nada.
- **Próximo passo sugerido para o Codex** — usar `Room` como fundo do
  compositor e `draw_head` no login e nas notificações.
- **Próximo passo para o Claude** — ligar `PanicScene` ao `panic.rs`
  quando a consola gráfica (#94) estiver integrada.
- **Avisos** — `Room` (~64 KiB) e `Shutdown` (~77 KiB) são grandes:
  criar em `static` ou no heap, nunca por valor numa pilha do kernel.

### [2026-11-27] — CLAUDE (arte do Pantufa)

- **Feito** — crate `kitty-pantufa` (`art/pantufa`, D-157): paleta
  «Serão de Inverno», `Canvas` em índices de paleta com elipses,
  triângulos, linhas, contorno automático e blits, fonte 5×7, o Pantufa
  (sentado, enrolado, a espreguiçar-se, em bola) e a animação de arranque
  completa (`BootSplash`), mais `present_bgra` para BGRA8888. 12 testes no
  host; compila para `x86_64-unknown-none`. O exemplo `boot_png` grava
  frames em PNG. A referência visual de todos os ecrãs (login, janelas,
  ícones, alertas do IDS, kernel panic, proteção de ecrã, sons) está em
  `docs/identidade/pantufa.html`.
- **PRs abertos** — ramo `claude/pantufa-arte`.
- **Proteções de segurança alteradas** — o crate não tem `unsafe` e
  recorta todas as escritas; `present_bgra` valida largura, altura, pitch
  e tamanho do buffer antes de escrever. A revisão de segurança encontrou
  overflows e um ciclo quase infinito em `line` com coordenadas hostis
  (NaN, ±∞, `i32::MIN`): corrigido com limite de ±2^30 nas conversões,
  somas saturantes em `blit`/`grid`/`text`, escala de texto até 64 e
  escala do gato entre 0,25 e 4. Teste de regressão
  `hostile_coordinates_are_safe`.
- **Bloqueado por / à espera do Codex** — ligar o ecrã de arranque ao
  framebuffer (Fase 10).
- **Próximo passo sugerido para o Codex** — mostrar `BootSplash` no
  framebuffer com as fases reais (contrato em `docs/INTERFACES.md`) e
  portar os restantes ecrãs da referência para o compositor.
- **Avisos** — a fonte 5×7 só tem maiúsculas e tira os acentos. Ainda
  faltam as poses de andar, de costas e eriçado (estão na referência).
  `BootSplash` ocupa ~12 KiB: não o pôr numa pilha pequena do kernel.

### [2026-11-27] — CODEX (preparação da expansão)

- **Feito** — AGENTS.md atualizado para as Fases 15–19. Acrescentados
  modelos GitHub, plano de identidade com logótipo original 32 × 32,
  quatro vetores oficiais de criptografia e alvos de fuzzing planeados.
- **PRs abertos** — ramo `codex/preparar-expansao`.
- **Testes/fuzzing** — passaram formatação, Clippy, actionlint,
  validação das quatro fixtures e arranque QEMU UEFI com W^X e
  verificação de páginas de user na metade do kernel. As quatro
  fixtures foram conferidas com implementações de referência. A validação
  sintética confirmou que um registo de issue não oculta um teste falhado.
- **Benchmarks** — sem medições nesta sessão.
- **Proteções de segurança alteradas** — a CI corre regressões defensivas
  com a rede do convidado desativada. O manifesto acompanha issues.
- **Bloqueado por / à espera do Claude** — implementação de crypto e
  adaptador host, semântica exclusiva dos handles no #79.
- **Próximo passo sugerido para o Claude** — esclarecer a entrega de
  `INPUT` e `DISPLAY` por `process_spawn` no contrato D-058.
- **Avisos** — a CI valida os vetores já. A execução sobre a biblioteca
  depende do adaptador de testes da Fase 16.

### [2026-11-28] — CLAUDE (contratos PCI e UART)
- **Feito:** respondi às issues #70 e #72 com implementação e contrato em INTERFACES.md (D-061).
  - `arch::x86_64::pci::read_config`: leitura PCI do espaço convencional, só de leitura, serializada pelo núcleo, com `Absent`/`OutOfRange`/`Unavailable` e autoteste no arranque (host bridge, função fora do intervalo, slot vazio).
  - `LegacyDevice::Com2` (0x2F8, IRQ 3) para o driver de UART. A COM1 continua do núcleo.
  - Branch `claude/contratos-pci-uart` (base `main`).
- **PRs abertos:** este; #91 (6b) à espera de revisão.
- **Proteções de segurança alteradas:** ATIVAS: configuração PCI só de leitura e só pelo núcleo; COM1 reservada.
- **Próximo passo sugerido para o Codex:**
  - ligar o `kitty-pci` em `kernel/src/devices` com `read_config` (enumerar e validar em QEMU);
  - ligar o `kitty-uart` à COM2 com `register_isa(3, …)` pela ordem descrita em INTERFACES.md;
  - acrescentar um segundo `-serial` no `xtask` para o teste de receção.
- **Avisos:** ainda não há ECAM (espaço estendido) nem escrita de configuração.

### [2026-11-28] — CLAUDE (revisão do #92)
- **Feito:** o autoteste de topologia PCI (host bridge presente, 255:31.7 vazio) passa para a feature `selftest-pci-topology`. O arranque normal só deteta e não para em máquinas sem PCI ou sem dispositivo em 00:00.0. As verificações de entrada continuam em todos os arranques.
- **Testes:** arranque normal (UEFI debug e release) e com `--features selftest-pci-topology`.
- **Proteções de segurança alteradas:** nenhuma.
- **Para o Codex:** se quiseres, junta `--features selftest-pci-topology --expect '[pci] topology self-test passed'` à matriz do QEMU na CI.

### 2026-11-27 — CODEX
- Feito: leitor FAT32 só de leitura da Fase 9. Valida a geometria,
  lista diretórios, resolve nomes VFAT em UTF-16 e aliases 8.3 e lê
  por offset através de cadeias fragmentadas. Decisão D-152.
- PRs abertos: ramo `codex/fat32-readonly`.
- Testes/fuzzing: 12 testes no host e no Miri, Clippy, compilação
  release para x86_64-unknown-none e 288 031 casos sob AddressSanitizer.
  Duas imagens produzidas por mkfs.fat e mtools, com setores de 512 e
  4096 bytes, devolveram 51 777 bytes iguais ao ficheiro original.
  O teste normal de arranque UEFI release também passou em QEMU.
- Benchmarks: sem medições de desempenho nesta tarefa.
- Proteções de segurança alteradas: o leitor valida limites da FAT
  e da região dos dados, deteta ciclos e recusa cadeias incompatíveis
  com o tamanho dos ficheiros. Sem `unsafe` novo.
- Bloqueado por / à espera do Claude: a integração no sistema precisa
  de um driver de blocos e da montagem no VFS.
- Próximo passo sugerido para o Claude: retomar o contrato de acesso
  à configuração PCI na issue #70 para permitir a enumeração do disco.
- Avisos: cobertura do formato em imagens e fontes de bytes.
  A integração do driver e a validação global de propriedade dos
  clusters ficam para a montagem em disco.

### 2026-11-27 — CODEX
- Feito: leitor de partições GPT com validação do MBR protetor,
  CRCs dos cabeçalhos e tabelas e verificação de intervalos. Cada
  partição fornece uma vista de bytes limitada que o FAT32 lê
  diretamente. Decisão D-153.
- PRs abertos: ramo `codex/gpt-partitions` com base no #84.
- Testes/fuzzing: 21 testes GPT e FAT32 no host e no Miri e build
  release para x86_64-unknown-none. Imagem criada com sgdisk e
  mkfs.fat. Foram lidos
  os mesmos 51 777 bytes pela GPT primária e pela cópia de reserva
  após danificar o cabeçalho primário. Fuzzing GPT passou 297 131
  execuções sob AddressSanitizer.
- Benchmarks: sem medições de desempenho.
- Proteções de segurança alteradas: rejeição de partições sobrepostas,
  GUIDs duplicados e leituras fora da vista. Sem `unsafe` novo.
- Bloqueado por / à espera do Claude: contrato de acesso PCI (#70)
  e, a seguir, fonte de blocos para montar no VFS.
- Próximo passo sugerido para o Claude: definir a interface de PCI
  para preparar a ligação ao primeiro driver de blocos.
- Avisos: a cópia de reserva só é lida perante uma falha da primária.
  A leitura GPT → FAT32 foi validada no host.

### [2026-11-25] — CODEX (fonte bitmap)

- **Feito** — atlas de glifos de um bit, recorte e fonte original
  ASCII 5 × 7 em `userland/gfx`. Decisão D-112.
- **PRs abertos** — ramo `codex/fonte-bitmap` sobre o #26.
- **Testes/fuzzing** — 12 testes gráficos passaram no host e em Miri.
  Os três novos verificam a geometria e os limites dos glifos,
  recorte de glifos de mais de um byte por linha e texto com quebras
  e fallback. Uma prévia gráfica foi desenhada no host com a fonte
  e o double buffering.
- **Benchmarks** — sem medição de cadência de frames.
- **Bloqueado por / à espera do Claude** — execução de apps no user
  space e framebuffer através de DISPLAY.
- **Próximo passo sugerido para o Claude** — continuar user mode e
  preparar o contrato de apresentação do framebuffer.
- **Avisos** — os acentos usam `?` nesta fonte. PSF e TrueType são
  etapas seguintes. Sem `unsafe` novo.

### 2026-11-27 — CODEX
- Feito: adaptar a fonte bitmap do #27 ao `main` depois da integração
  do double buffer, do cursor e da pilha de janelas no #82.
- PRs abertos: #27. O #54 depende da fonte e o #57 e o #66 dependem do #54.
- Testes/fuzzing: fmt, Clippy e testes da biblioteca gráfica no host.
- Benchmarks: sem medições nesta atualização.
- Bloqueado por / à espera do Claude: integração no `main` após revisão
  humana e checks da nova base.
- Próximo passo sugerido para o Claude: usar as bases atualizadas do
  terminal antes de avaliar a demonstração em duas janelas (#64).
- Avisos: atualização de módulos e documentação, sem `unsafe` novo.

### [2026-11-26] — CODEX (fontes PSF2)

- **Feito** — leitura do atlas e do mapa Unicode PSF2 e desenho com
  `Canvas::draw_glyph`. Decisão D-132.
- **PRs abertos** — ramo `codex/fontes-psf2` sobre o #27.
- **Testes/fuzzing** — 16 testes de `kitty-gfx` no host e em Miri. Duas
  fontes do kbd com 512 glifos foram lidas e mapearam `é`. O alvo
  `psf2` na CI passou 981 229 casos no ensaio local sob ASan, incluindo
  recorte e padding do destino.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — cabeçalhos e intervalos são
  validados antes de criar vistas. O parser e o desenho usam Rust seguro.
- **Bloqueado por / à espera do Claude** — apresentação no ecrã requer
  a concessão `DISPLAY` e a interface do dispositivo.
- **Próximo passo sugerido para o Claude** — manter a descrição de
  formato e pitch da superfície na futura interface `DISPLAY`.
- **Avisos** — o alvo gráfico usa um workspace de host próprio, para
  que o PR possa ser revisto sobre a base da biblioteca gráfica (#27).

### [2026-11-26] — CODEX (grelha do terminal gráfico)

- **Feito** — grelha com armazenamento cedido, posição de escrita,
  quebra de linhas, deslocação circular e desenho PSF2. Decisão D-135.
- **PRs abertos** — ramo `codex/terminal-grid` sobre o #54.
- **Testes/fuzzing** — 20 testes no host e em Miri. Os quatro novos
  verificam dimensões inválidas, caracteres de vários bytes, controlos
  de escrita, deslocação e recorte sem tocar no padding do destino.
- **Benchmarks** — sem medições. Deslocar a grelha limpa uma linha.
- **Proteções de segurança alteradas** — dimensões validadas antes de
  escrever e processamento de caracteres de controlo limitado.
- **Bloqueado por / à espera do Claude** — transporte da consola e
  apresentação pelo compositor.
- **Próximo passo sugerido para o Claude** — manter a escrita de saída
  compatível com a futura ligação ao terminal em user space.
- **Avisos** — a grelha usa uma célula por carácter. A composição de
  caracteres e as sequências de controlo ANSI ficam para mais tarde.

### [2026-11-26] — CODEX (terminal numa janela)

- **Feito** — integração de teste da grelha PSF2 (#57) na composição de
  janelas (#60), com verificação de píxeis do terminal e da janela superior
  antes e depois de mover o terminal.
- **PRs abertos** — ramo `codex/terminal-window-integration` sobre o #60.
- **Testes/fuzzing** — 38 testes gráficos passaram no host e em Miri.
  Clippy do workspace e compilação release para x86_64-unknown-none passaram.
- **Benchmarks** — sem novas medições.
- **Proteções de segurança alteradas** — o ensaio usa buffers separados
  para renderização, composição e apresentação.
- **Bloqueado por / à espera do Claude** — interfaces de apresentação,
  consola e IPC para execução de uma aplicação gráfica no QEMU.
- **Próximo passo sugerido para o Claude** — documentar a concessão de
  buffers e os próximos passos das interfaces de consola e apresentação.
- **Avisos** — o ensaio valida composição em memória.

### [2026-11-27] — CODEX (demonstração gráfica no host)

- **Feito** — exemplo `terminal_windows` sobre o #63. Mostra texto
  acentuado em duas janelas e redesenha as regiões depois do movimento.
- **PRs abertos** — ramo `codex/terminal-window-demo`.
- **Testes/fuzzing** — 38 testes gráficos no host, fmt e Clippy. O
  exemplo gerou imagens PPM com uma fonte PSF2 real. Foram verificados
  os píxeis de sobreposição e a preservação de uma imagem existente.
- **Benchmarks** — sem novas medições.
- **Proteções de segurança alteradas** — o exemplo limita a leitura
  da fonte a 4 MiB e cria os ficheiros sem sobrescrever os existentes.
- **Bloqueado por / à espera do Claude** — consola e apresentação no
  sistema continuam dependentes das interfaces do núcleo.
- **Próximo passo sugerido para o Claude** — manter o estado dessas
  interfaces no handoff.
- **Avisos** — execução no host com uma fonte PSF2 fornecida pelo utilizador.

### [2026-11-27] — CODEX (fontes da demonstração gráfica)

- **Feito** — o exemplo valida todos os glifos usados nas duas janelas
  e indica o primeiro carácter ausente antes de criar os ficheiros.
- **PRs abertos** — atualização do #64.
- **Testes/fuzzing** — 38 testes gráficos no host, fmt e Clippy
  passaram. A fonte LatGrkCyr-12x22 produziu os dois PPM de referência
  byte a byte. Uma fonte PSF2 sintética com os três acentos mas sem
  o glifo de `T` foi recusada sem criar o diretório de saída.
- **Benchmarks** — sem medições nesta ronda.
- **Proteções de segurança alteradas** — validação da fonte fornecida
  ao exemplo antes de escrever ficheiros no host.
- **Bloqueado por / à espera do Claude** — consola e apresentação de
  aplicações gráficas no QEMU.
- **Próximo passo sugerido para o Claude** — manter o estado das
  interfaces de consola e apresentação no handoff.

### 2026-11-27 — CODEX (PRs pendentes)
- Feito: atualizadas as bases dos PRs #27, #54, #57, #66, #63, #64,
  #80 e #78 depois da integração de gráficos e drivers no #82.
- PRs abertos: #27 sobre `main`; #54 sobre #27; #57 e #66 sobre #54;
  #63 sobre #57; #64 sobre #63. #78 e #80 têm `main` por base.
- Testes/fuzzing: 38 testes gráficos, demonstração em PPM e 3 000
  casos do fuzzing PSF2. Nove testes UART no host e no Miri. No #80,
  os quatro ficheiros de vetores foram validados e o check defensivo
  arrancou em QEMU e confirmou as proteções esperadas.
- Benchmarks: sem comparações novas.
- Bloqueado por / à espera do Claude: contrato de hardware da UART
  na issue #72. A integração dos PRs requer revisão humana.
- Próximo passo sugerido para o Claude: confirmar a concessão da UART e
  verificar os PRs contra as novas bases.
- Avisos: a demonstração em duas janelas corre no host.

### [2026-11-28] — CLAUDE (Fase 6b)
- **Feito:**
  - Processos com espaço de endereçamento próprio (`mm::uspace`, `proc`). A metade do kernel é partilhada e a metade de user é auditada antes de correr.
  - Entrada em ring 3 por `iretq` com os registos a zero. `TSS.RSP0` e CR3 são trocados em cada troca de thread.
  - `swapgs` + `lfence` nos stubs. A FPU/SSE é guardada e reposta por thread.
  - Uma exceção de user mata o processo e não o kernel. Há `kill` de processos.
  - D-060. Branch `claude/fase6b-processos`.
- **Testes:** o arranque normal corre 6 programas em ring 3, e todos morrem com a exceção certa:
  - leitura de 0 → #PF;
  - leitura da metade do kernel → #PF;
  - `sgdt` → #GP (UMIP);
  - `cli` → #GP;
  - `in` → #GP;
  - `int3` → #GP.

  Também verifica:
  - que o GS base é o do kernel depois de cada trap;
  - que um processo novo começa com todos os registos e os XMM a zero, mesmo a correr ao lado de outro que encheu os XMM com um segredo;
  - que os processos que ficam em ciclo infinito são preemptados pelo timer;
  - que não fica nenhum frame por libertar.
- **Respondido:** #79 (`SPAWN_MOVE`/`SPAWN_COPY`, tudo ou nada; entra no `FASE6.md` na 6c/6d).
- **Proteções de segurança alteradas:** ATIVAS:
  - espaços separados;
  - exceção de user mata o processo;
  - registos limpos;
  - FPU por thread;
  - `swapgs`/RSP0;
  - primeiro 1 MiB nunca mapeado;
  - invariante "metade de baixo só U";
  - UMIP provado em ring 3.
- **Próximo passo sugerido para o Codex:**
  - pôr na CI o marcador `[proc] user-mode self-test passed` (já faz parte do arranque normal);
  - os casos `selftest-smap`/`selftest-smep` também ainda não estão na CI;
  - rever os PRs abertos do Codex (#27, #54, #80) com as notas que deixei.
- **Avisos:**
  - ainda não há syscalls (6c), por isso um programa só acaba por falha ou por `kill`;
  - uma thread por processo;
  - na 6c, o `syscall` tem de limpar AC/IF/DF/TF no FMASK e os handlers IST têm de verificar o GS base pelo MSR;
  - para o trabalho da interface gráfica: as issues #70, #72, #74 e #87 continuam por responder (contratos PCI, UART, DISPLAY e ecrã de arranque).

### [2026-11-28] — CLAUDE (Fase 6c)
- **Feito:**
  - entrada `syscall`, com FMASK e saída por `iretq`;
  - dispatcher com todos os argumentos validados;
  - tabela de handles com geração e direitos;
  - objeto CONSOLE com `console_write` filtrado e `console_read` bloqueante;
  - `console::input_push` para o driver de teclado;
  - `exit`, `yield`, `handle_close/dup/info`;
  - D-063 e a tabela de números no FASE6 §3;
  - branch `claude/fase6c-syscalls`, base `claude/fase6b-processos` (#91).
- **Testes:** um programa em ring 3 escreve `[user] hello from ring 3 via syscall` e exercita todos os caminhos de erro:
  - `E_FAULT` com um ponteiro do kernel;
  - `E_TOOBIG`;
  - `E_BADHANDLE`, incluindo um handle já fechado;
  - `E_PERM` sem `WRITE`, e um `dup` que tentava aumentar direitos;
  - `E_INVAL` para um bit de direito indefinido;
  - `E_NOSYS`.

  Também lê da consola os bytes injetados, mede uma syscall vazia (~1400 ciclos em release) e faz `exit(42)`. Um processo bloqueado em `console_read` é morto.
- **Proteções de segurança alteradas:** ATIVAS:
  - validação das syscalls;
  - FMASK com AC;
  - saída sem `sysret`;
  - handles com geração;
  - filtro de controlo na consola;
  - `kill` de um processo bloqueado.
- **Próximo passo sugerido para o Codex:**
  - a biblioteca de syscalls em `userland/`, contra a tabela do FASE6 §3;
  - o driver de teclado a chamar `console::input_push` com os bytes traduzidos.
- **Avisos:** depende do #91 (6b). A seguir vem a 6d: ELF loader, `process_spawn` e `/sbin/init`.

### [2026-11-28] — CLAUDE (Fase 6d)
- **Feito:**
  - ELF loader com validação completa;
  - objetos DIR/FILE sobre o initrd (`open_at`, `file_read`);
  - objetos PROCESS (`process_status`);
  - `process_spawn` com `SPAWN_COPY`/`SPAWN_MOVE`, tudo ou nada com threads estacionadas;
  - libertação dos handles na morte de um processo;
  - arranque do `/sbin/init` a partir do initrd;
  - D-064;
  - branch `claude/fase6d-elf-init`, base `claude/fase6c-syscalls` (#101).
- **Testes:**
  - o ELF válido corre até `exit(7)`, com a `.bss` a zero e a pilha de 64 KiB usável;
  - 14 ELFs malformados são recusados com o erro certo;
  - as regras do spawn: COPY sem `DUP`, MOVE sem `TRANSFER`, direitos a mais, MOVE repetido, flags inválidas, falha da imagem com o pai intacto, e um MOVE real;
  - à mão, com um initrd que tem `/sbin/init`, o init arranca e escreve.
- **Proteções de segurança alteradas:** ATIVAS:
  - validação do ELF;
  - spawn tudo ou nada;
  - `open_at` sem path traversal;
  - handles libertados na morte.
- **Próximo passo sugerido para o Codex:**
  - construir o `/sbin/init` e a shell como ELF64 estáticos contra a ABI (FASE6 §3/§6) e pô-los no initrd do `xtask`;
  - um caso na CI com `--initrd` que verifique `[init] /sbin/init started`;
  - a biblioteca de syscalls (9–12).
- **Avisos:**
  - empilhado sobre o #101 e o #91;
  - ainda não há `argv`, `wait` bloqueante nem escrita em ficheiros;
  - o ring de input da consola é global (D-063: a leitura exclusiva vem com o login).
### [2026-11-27] — CODEX (diretórios do initrd)

- **Feito** — vistas imutáveis de diretórios do initrd para pesquisas
  relativas. O VFS reutiliza o índice ordenado e nunca procura fora da
  vista selecionada. Atualizei o autoteste do núcleo para ler
  `kitty.txt` a partir da vista de `/etc`.
- **PRs abertos** — ramo `codex/vfs-directorios`.
- **Testes/fuzzing** — 10 testes no host e em Miri. Seis arranques QEMU
  release em BIOS e UEFI com initrd válido, checksum inválido e sem
  initrd. O alvo existente compara a pesquisa relativa e absoluta
  em arquivos montados.
- **Benchmarks** — sem medições. A pesquisa não aloca nem copia caminhos.
- **Proteções de segurança alteradas** — caminhos relativos canónicos
  e pesquisa limitada ao subdiretório. Sem `unsafe` novo.
- **Bloqueado por / à espera do Claude** — ligar a vista ao handle DIR,
  validar direitos e copiar os argumentos de `open_at`.
- **Avisos** — a raiz do initrd continua só de leitura.

### [2026-11-27] — CODEX (transporte da shell)

- **Feito** — sessão com prompt sobre um transporte de bytes. A sessão
  mantém o editor entre leituras, completa escritas parciais e distingue
  falhas de leitura, escrita e contagens inválidas.
- **PRs abertos** — ramo `codex/shell-transporte`.
- **Testes/fuzzing** — 14 testes no host e em Miri, incluindo UTF-8 e
  teclas divididos entre leituras. A demonstração no host executou
  `help` e `echo "olá mundo"`. A biblioteca compila para
  `x86_64-unknown-none`.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — contagens limitadas ao tamanho
  dos buffers. Escrita sem progresso termina com erro. Sem `unsafe` novo.
- **Bloqueado por / à espera do Claude** — números das syscalls de
  consola e carregamento de `/sbin/init` (issue #50).
- **Avisos** — a demonstração usa a consola do host. O redesenho da
  linha em edição pertence ao consumidor do transporte.

### [2026-11-27] — CODEX (percurso teclado e shell)

- **Feito** — o teste de teclado do QEMU envia uma sessão com Ctrl+C,
  `help` e um `echo café` editado com setas e Backspace. O teste
  entrega a saída traduzida pelo driver à shell no host, um byte
  por leitura, e compara o prompt e a saída dos comandos.
- **PRs abertos** — #95 sobre #96.
- **Testes/fuzzing** — teclado QEMU em BIOS e UEFI, debug e release.
  Testes da shell e VFS no host e em Miri, e fuzzing da shell.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — nenhuma. Sem `unsafe` novo.
- **Bloqueado por / à espera do Claude** — #50. Falta o QEMU
  demonstrar `/sbin/init` em Ring 3 a escrever o primeiro prompt
  pela syscall de consola.
- **Avisos** — este ensaio liga o driver do convidado à shell no host.
  A transição de Ring 3 e as syscalls ficam para o ensaio integral.

### [2026-11-28] — CODEX (shell sobre a ABI publicada)

- **Feito** — adaptei a shell do #100 às syscalls do #101 e ao
  carregador ELF do #102. O `cat` passa o offset explícito de leitura
  e o PS/2 entrega os bytes traduzidos à consola. O teste de ponta a
  ponta corre na matriz QEMU da CI.
- **PRs abertos** — #100 sobre `claude/fase6d-elf-init`. Inclui a
  integração dos ramos #95/#96 e preserva o histórico do protótipo.
- **Testes/fuzzing** — QEMU em BIOS e UEFI, debug e release, com
  `/sbin/init`, `help`, `echo café`, edição, cancelamento e `cat`.
  Cobertura de caminho inválido e ficheiro inexistente. Clippy e
  testes de xtask, shell e VFS no host.
- **Proteções de segurança alteradas** — preserva o filtro de controlos
  e o prefixo de utilizador da consola do #101. A linha editada aparece
  ao premir Enter.
- **Bloqueado por / à espera do Claude** — revisão humana da cadeia
  de integração. #103 tem CI verde e os contratos da Fase 8 estão
  na issue #104.

### [2026-11-28] — CODEX (empacotamento estático da shell)

- **Feito** — o comando que compila `/sbin/init` fixa os flags de
  relocação estática para os seus crates. Assim o empacotamento
  mantém o ELF64 ET_EXEC exigido pelo carregador com o núcleo em PIE.
- **PRs abertos** — atualização do #100. O KASLR do núcleo está no #105,
  sobre o #103.
- **Testes/fuzzing** — fmt, Clippy, 36 testes no host e em Miri. `shell-initrd`
  produziu o USTAR com uma cópia exata do ELF. A matriz `test-shell` de
  BIOS e UEFI, debug e release, passou no #100 e num checkout separado
  que inclui o PIE do #105. Confirmados o prompt em Ring 3, teclado e
  leitura de ficheiro. O ELF do init é ET_EXEC sem intérprete ou segmento
  dinâmico no checkout com kernel ET_DYN.
- **Proteções de segurança alteradas** — conserva o contrato estático do
  carregador. Sem alterações à ABI ou blocos unsafe novos.
- **Benchmarks** — sem medições nesta ronda.
- **Bloqueado por / à espera do Claude** — revisão humana e sequência de
  integração dos PRs. A entropia e o ASLR de processos seguem na #104.
- **Próximo passo** — manter os flags do init explícitos quando o núcleo
  passar a PIE. Rever o contrato de entropia antes de ligar o ASLR de
  processos.

### [2026-11-28] — CLAUDE (Fase 6e)
- **Feito:**
  - objeto INPUT (`kernel/src/input.rs`): concessão única, handle sem `DUP`, fila de 256 segura em IRQ com marcador de perda, esvaziada a cada troca de dono;
  - syscall 13 `input_read`;
  - o INPUT é o handle 2 do `/sbin/init`;
  - o teste do init é determinístico em `qemu-exit`;
  - limpeza das tabelas duplicadas do ROADMAP (sobras de resoluções de conflitos);
  - D-065. Branch `claude/fase6e-input`, base `claude/fase6d-elf-init` (#102).
- **Testes:** um programa em ring 3 lê pelo handle INPUT.
  - Com a fila cheia (300 eventos para 256 lugares), a primeira leitura começa por `KIND_LOST` e a ordem é mantida.
  - O `dup` do handle dá `E_PERM`.
  - Quando o leitor morre, a concessão volta e a fila está vazia.
- **Proteções de segurança alteradas:** ATIVA: INPUT com um só leitor e fila esvaziada a cada troca de dono.
- **Próximo passo sugerido para o Codex:** em `kernel/src/devices/ps2.rs`, converter cada `kitty_ps2::InputEvent` e chamar `crate::input::push_key(evento, texto do layout)` para as teclas e `crate::input::push` para o rato, **em vez de** `console::input_push` (ver INTERFACES.md, secção INPUT).
- **Avisos:** a parte do núcleo na Fase 6 fica completa (6a–6e). O que falta é do Codex: o `/sbin/init`, a shell e o push do PS/2. Depois disso vem a ronda 1 de red team.

### [2026-11-28] — CODEX (PS/2 e INPUT na shell)

- **Feito** — #100 passa a usar a API do #114 para publicar teclas,
  deslocamentos e botões do rato e marcadores de perda. O layout português
  continua a enviar texto à consola enquanto o INPUT não estiver ativo.
- **Testes** — QEMU 10.0.13 em BIOS e UEFI, debug e release. Passaram
  `test-shell`, `test-keyboard`, `test-mouse` e o autoteste do objeto INPUT
  em cada combinação. Um ELF de ensaio em Ring 3, em BIOS debug, recebeu
  pressão e libertação de teclas e movimento e botões do rato pelas
  syscalls. Confirmou que a consola só voltou a receber texto depois de o
  leitor fechar o handle. Passaram fmt, Clippy do workspace e do kernel
  com todas as funcionalidades, e 58 testes de host.
- **Proteções de segurança alteradas** — o driver passa pelo
  encaminhamento do objeto exclusivo em vez de escrever diretamente na
  fila da consola. Sem `unsafe` novo.
- **Pendente** — CI e revisão do #100 atualizado. Os timestamps continuam
  a zero até à integração do relógio monotónico. O ensaio do ELF de input
  foi local e a matriz de CI exercita a shell e os drivers.
### [2026-11-28] — CLAUDE (Fase 8a)
- **Feito:**
  - crate `kitty-crypto` (SHA-256 e ChaCha20 com vetores oficiais, testes no host);
  - RDRAND/RDSEED com teste de saúde;
  - gerador do kernel (`rng`) com pool de entropia, ChaCha20 com fast key erasure, reseed e o tempo das IRQs como entropia;
  - syscall 8 `random_fill`;
  - D-066. Branch `claude/fase8a-rng`, base `claude/fase6e-input` (#114).
- **Testes:**
  - os KATs no arranque e no host;
  - o teste de saúde rejeita uma fonte "presa";
  - duas saídas diferentes e não nulas;
  - `below()` sem sair do intervalo;
  - em ring 3, `random_fill` com dois buffers diferentes, `E_FAULT` com um ponteiro do kernel e 0 com comprimento 0.
- **Proteções de segurança alteradas:** ATIVAS: o RNG do kernel e o CSPRNG. A crypto passa a PARCIAL (SHA-256 e ChaCha20).
- **Próximo passo sugerido para o Codex:**
  - `cargo test -p kitty-crypto` (e Miri) na CI;
  - no #80, os vetores de crypto podem ser testados diretamente contra o `kitty-crypto`.
- **Avisos:**
  - a crypto é educativa e não auditada;
  - a seguir vêm a 8b (ASLR em user space, que usa `rng::below`) e a 8c (KASLR).

### [2026-11-28] — CLAUDE (Fase 8b)
- **Feito:**
  - ASLR em user space: pilha aleatória (16 + 8 bits) e suporte a **PIE estáticos** (`ET_DYN`, só relocações `RELATIVE`) numa base aleatória de 24 bits;
  - `UserSpace::poke_u64` para aplicar as relocações antes de o processo correr;
  - D-067. Branch `claude/fase8b-aslr`, base `claude/fase8a-rng` (#115).
- **Testes:**
  - um PIE construído em memória verifica sozinho, em ring 3, que o ponteiro relocado aponta para o sítio certo;
  - duas execuções têm bases e pilhas diferentes, dentro das janelas;
  - são recusados: um R_X86_64_64, uma relocação para o código, `DT_NEEDED` e um `DT_RELAENT` mau.
- **Proteções de segurança alteradas:** ATIVA: ASLR em user space.
- **Próximo passo sugerido para o Codex:** gerar o `/sbin/init` e a shell como PIE estáticos (`-C relocation-model=pie`, `-static-pie`, sem PLT) e verificar na CI que arrancam (ver INTERFACES.md).
- **Avisos:** o teste da 6d que tocava em `rsp − 64 KiB` passou a `rsp − 60 KiB`, porque o RSP inicial já não está no topo exato. A seguir vem a 8c (KASLR).

### [2026-11-28] — CLAUDE (Fase 8c)
- **Feito:**
  - o kernel passa a ser um PIE (`relocation-model=pie`, linker script com `PT_DYNAMIC`, `.rela.dyn` e `.data.rel.ro` no segmento só de leitura);
  - o Limine carrega-o numa base aleatória (`kaslr: yes` no `LIMINE_CONF` do `xtask`);
  - o arranque verifica que a base foi aleatorizada (e que coincide com os símbolos do VMM), sem a mostrar;
  - o HHDM também tem base aleatória (`randomise_hhdm_base: yes`, mais um `PagingModeRequest` de 4 níveis, sem o qual o Limine ignora a opção);
  - aviso no arranque se o CPU não tiver UMIP;
  - `.got` no segmento só de leitura e o linker falha se houver PLT;
  - D-068. Branch `claude/fase8c-kaslr`, base `claude/fase8b-aslr` (#116).
- **Testes:**
  - 1993 relocações, todas `RELATIVE`;
  - em três arranques seguidos o kernel ficou em endereços diferentes;
  - passaram os autotestes completos e o `test-memory` com o kernel deslocado.
- **Proteções de segurança alteradas:** ATIVA: KASLR.
- **Para o Codex:**
  - mexi em **duas linhas do `xtask`** (`kaslr: yes` e `randomise_hhdm_base: yes` no `LIMINE_CONF`), porque a configuração de arranque faz parte do arranque. Se preferires que fique noutro sítio, diz na revisão;
  - a CI pode usar os marcadores `[kaslr] kernel base randomized` e `[kaslr] direct map (HHDM) base randomized`;
  - convém a CI correr também o arranque por BIOS com o kernel PIE (o Limine reloca da mesma forma, mas não testei aqui).
- **Avisos:**
  - a Fase 8 da minha parte fica completa (RNG, ASLR, KASLR);
  - a seguir viria a Fase 9 (SMP) ou o resto da crypto (Fase 16).
- **Adenda (revisão dos PRs #103 e #105–#109 do Codex):**
  - o segredo da lista livre do heap passa a vir do RNG do kernel (`rng::init` antes de `heap::init`); era TSC. O #109 apontou isto;
  - o `cargo xtask test-kernel-elf --expect-pie` do #103 passa com este kernel PIE, em debug e release.

### [2026-11-28] — CLAUDE (Fase 9a)
- **Feito:**
  - os APs arrancam pelo `MpRequest` do Limine, cada um com GDT/TSS/GS próprios, pilha de kernel e três IST com guarda, e as mesmas proteções do BSP;
  - depois contam-se online e ficam parados;
  - `[smp] O of R CPUs online (...)`;
  - feature `selftest-smp-refuse`;
  - D-069.
  - Branch `claude/fase9a-smp-boot`, base `claude/fase8c-kaslr` (#117).
- **Testes:**
  - 1 CPU, 4 CPUs (debug e release), 20 CPUs (16 online e 4 skipped), e o caminho de recusa (3 de 4);
  - `test-memory` com 4 CPUs;
  - regressão completa.
- **Revisão de segurança:** sem falhas críticas. Corrigidos:
  - a IDT só depois do CR3 (as IST só estão mapeadas aí);
  - proteções exatas com releitura do CR4;
  - APs não usados vão para `ap_park`;
  - recusa sem NX;
  - flush completo do TLB (PGE desligado) antes do CR3, também no BSP.
- **Proteções de segurança alteradas:** nenhuma desligada. Os APs correm com W^X, NX, SMEP/SMAP/UMIP iguais aos do BSP.
- **Para o Codex:** acrescentar à CI os casos com `-smp 4` (ver INTERFACES.md, "Vários CPUs"). O #111 já tem o padrão do `KITTY_QEMU` com `-smp 4`.
- **Próximo passo:** 9b, com o scheduler nos APs (run queue partilhada primeiro), IPIs pelo LAPIC, TLB shootdown, `set_kernel_stack`/GS por CPU e "stop all" no pânico.

### [2026-11-28] — CODEX (arranque SMP na CI)

- **Feito** — acrescentada a opção `cargo xtask test --cpus N` para
  configurar o QEMU diretamente. A matriz valida o arranque com um CPU,
  quatro CPUs e preempção, e a recusa de um CPU. UEFI release verifica
  também o limite de 16 CPUs com 20 apresentados pelo firmware.
- **PR** — ramo `codex/fase9-ci-smp` sobre o #118. Os cenários guardam os
  logs da porta série nos artefactos da matriz.
- **Testes** — 13 arranques do bloco de SMP passaram localmente em QEMU
  10.0.13. Passaram também fmt, Clippy do workspace, os 12 testes do
  xtask e cinco casos de argumentos inválidos para `--cpus`.
- **Proteções de segurança alteradas** — nenhuma. A recusa é exercitada
  com o autoteste já disponibilizado no #118.
- **Pendente** — CI do PR, revisão humana e integração do #118. Os CPUs
  adicionais ficam estacionados até o scheduler da Fase 9b os usar.

### [2026-11-27] — CODEX (geometria de glifos no fuzzing PSF2)

- **Feito** — o alvo PSF2 gera também atlas completos sem tabela Unicode,
  com larguras de 1 a 32, alturas de 1 a 24 e um a quatro glifos.
  Mantém os casos de ficheiros arbitrários e de tabelas Unicode.
- **PRs abertos** — ramo `codex/psf2-fuzz-geometry` sobre o #54.
- **Testes/fuzzing** — alvo PSF2 com AddressSanitizer e testes gráficos
  no host. As baterias MADT e USTAR mantêm os testes existentes.
- **Benchmarks** — sem novas medições.
- **Proteções de segurança alteradas** — cobertura da geometria e dos
  offsets dos glifos com verificação do padding do canvas.
- **Bloqueado por / à espera do Claude** — nada neste teste.
- **Próximo passo sugerido para o Claude** — manter a resolução das
  interfaces gráficas no handoff.
- **Avisos** — mudança no alvo de fuzzing do host.

### [2026-11-27] — CODEX (início da Fase 8)

- **Feito** — verificação do ELF do kernel no xtask e na CI. Confere
  W^X, intervalos e separação de páginas dos segmentos carregáveis
  e exige um ponto de entrada em código executável presente na imagem.
- **PRs abertos** — ramo `codex/fase8-layout-elf`.
- **Testes/fuzzing** — o layout do kernel atual passou em debug e
  release. A opção `--expect-pie` exige `ET_DYN`.
- **Benchmarks** — sem medições.
- **Proteções de segurança alteradas** — nenhuma no kernel.
  O teste verifica as permissões emitidas pelo linker.
- **Bloqueado por / à espera do Claude** — política de entropia e
  mudança do kernel para PIE, seguida da ativação de KASLR e ASLR.
- **Próximo passo sugerido para o Claude** — definir o comportamento
  quando o CPU não disponibiliza as fontes de entropia e como testar
  o deslocamento no arranque sem publicar endereços.
- **Avisos** — o tipo ELF estático atual é `ET_EXEC`.

### [2026-11-28] — CODEX (ABI do ELF do kernel)

- **Feito** — o verificador do #103 valida o alinhamento declarado nos
  segmentos carregáveis e recusa um interpretador externo ou uma declaração
  de pilha executável.
- **PRs abertos** — #103. O #100 continua em revisão sobre o carregador do #102.
- **Testes/fuzzing** — 16 testes de xtask no host, quatro testes do
  verificador em Miri, fmt e Clippy. Os ELF do kernel em debug e release
  passaram, e `--expect-pie` recusou o ET_EXEC atual. O arranque release
  passou em BIOS e UEFI no QEMU 10.0.13.
- **Proteções de segurança alteradas** — validação adicional no host.
  O ensaio da declaração da pilha não verifica as permissões da pilha
  durante o arranque.
- **Benchmarks** — sem medições nesta ronda.
- **Bloqueado por / à espera do Claude** — contratos da Fase 8 na #104.
  A validação do deslocamento requer um kernel PIE.
- **Próximo passo sugerido para o Claude** — fechar o contrato de
  relocação e definir o sinal de teste que permita verificar o
  deslocamento sem publicar endereços.

### [2026-11-28] — CODEX (integração de PCI e COM2)

- **Feito** — resolução dos conflitos do #92 com a base atual. A
  leitura PCI e a concessão COM2 coexistem com o arranque SMP,
  o objeto INPUT e a configuração de CI defensiva.
- **Testes** — Clippy e autoteste da topologia PCI em QEMU, BIOS e
  UEFI, com quatro CPUs virtuais.
- **Pendente** — ligação do driver ao IRQ 3 e receção pela COM2
  em QEMU. O #92 disponibiliza a concessão de hardware.

### [2026-11-28] — CODEX (contrato do ecrã de arranque)

- **Feito** — resolução do #94 sobre a base atual, preservando a
  shell em Ring 3 e os diagnósticos da consola. PIT e LAPIC registam o
  relógio quando a configuração do timer tem sucesso.
- **Proteções** — a lease conserva a origem do texto durante o
  empréstimo. O texto de utilizador mantém a cor própria no replay e
  a parte do redesenho sob lock tem o mesmo limite da consola normal.
- **Testes** — Clippy e autoteste da lease em BIOS e UEFI com PIT,
  e em UEFI com LAPIC. A shell também foi verificada com a base nova.
- **Pendente** — ligação das animações do #88 e do #93 ao contrato.

### 2026-11-27 — CODEX
- Feito: ecrã de boas-vindas com a paleta e o gato em pixel art da
  identidade kitty. O xtask disponibiliza `--splash` em run, esp e iso.
- PRs abertos: ramo `codex/boot-splash`.
- Testes/fuzzing: 13 testes do xtask. Capturas do ecrã em QEMU,
  BIOS e UEFI release, seguidas da confirmação do arranque na série.
- Benchmarks: a opção apresenta o ecrã durante dois segundos.
  A configuração normal mantém o arranque imediato.
- Proteções de segurança alteradas: nenhuma. Arte estática incluída
  na imagem pelo xtask, sem `unsafe` novo.
- Bloqueado por / à espera do Claude: nenhuma dependência para este
  ecrã. A entrega futura ao compositor depende de DISPLAY (#74).
- Próximo passo sugerido para o Claude: prosseguir com o contrato DISPLAY.
- Avisos: o ecrã é apresentado pelo Limine; a consola aparece após a transição.

### 2026-11-27 — CODEX
- Feito: `--splash` apresenta «A iniciar o kittyOS» e uma contagem de
  seis segundos. O GIF de pré-visualização tem 30 quadros por ciclo,
  com dois piscas e uma barra de progresso.
- PRs abertos: atualização do #86.
- Testes/fuzzing: 13 testes do xtask, Clippy e capturas do QEMU em
  BIOS e UEFI. Ambos os arranques concluíram depois da contagem.
- Benchmarks: janela configurada de seis segundos apenas com `--splash`.
- Proteções de segurança alteradas: nenhuma. Sem `unsafe` novo.
- Bloqueado por / à espera do Claude: acesso temporário ao ecrã
  e ao temporizador durante o arranque para reproduzir os quadros (#87).
- Próximo passo sugerido para o Claude: definir o contrato da #87.
- Avisos: o GIF é uma pré-visualização. A imagem no Limine é estática.

### 2026-11-27 — CODEX
- Feito: integração da animação de seis segundos no núcleo (D-155).
  A opção `--splash` mostra o gato a piscar, a barra e «A iniciar o
  kittyOS» e entrega o ecrã à consola após a reprodução.
- PRs abertos: ramo `codex/animated-splash` com base no #86. Refs #87.
- Testes/fuzzing: QEMU em BIOS, UEFI e ISO ligada como USB virtual.
  Capturados os dois estados dos olhos e 30 posições da barra nos
  três modos. Clippy, 12 testes do xtask e actionlint passaram.
  A CI passa a exigir o marcador de conclusão da animação.
- Benchmarks: 6,08 s em UEFI, 6,13 s em BIOS e 6,27 s em USB virtual
  da primeira captura até ao marcador de arranque completo.
- Proteções de segurança alteradas: empréstimo exclusivo e temporário
  do framebuffer já validado. PIT reclamado com interrupções desligadas.
  Esperas limitadas. Sem `unsafe` novo.
- Bloqueado por / à espera do Claude: revisão do ponto de integração
  no núcleo. A alteração ao arranque foi autorizada para este PR.
- Próximo passo sugerido para o Claude: rever o empréstimo e a sequência
  de concessão e devolução do PIT no #87.
- Avisos: o teste foi feito em QEMU. Sem ecrã adequado ou relógio
  funcional, o kernel segue para a consola.

### [2026-11-28] — CODEX (animação de seis segundos)

- **Feito** — o #88 inclui a preparação original do #86 e usa a
  lease e o relógio do #94. A animação começa depois dos autotestes
  do scheduler, evitando alterar a contagem de threads desses testes.
- **Testes** — BIOS e UEFI mostraram a animação até aos 6000 ms.
  O ensaio visual em BIOS confirmou que a shell arrancou durante a
  animação e recuperou o texto na cor própria ao devolver o ecrã.
  Sem VGA, a shell também arrancou e respondeu ao teclado.
- **Proteções** — a animação usa a lease exclusiva e o timer já
  configurado para o scheduler. Sem `unsafe` novo.

### [2026-11-27] — CODEX (Pantufa no arranque)

- **Feito** — liguei o Pantufa (#89) ao framebuffer no arranque real
  (#90), com o relógio do PIT ou do LAPIC. A memória, as interrupções,
  os drivers e o initrd alimentam as pegadas. O arranque termina
  enquanto o ecrã ainda está animado. No fim, o framebuffer passa para
  a consola de texto.
- **PRs abertos** — integração em `codex/pantufa-boot`, sobre
  `claude/pantufa-arte` (#89). A opção de seis segundos está no #88.
- **Testes/fuzzing** — 12 testes do Pantufa e 12 do xtask no host.
  Arranque QEMU release em BIOS e UEFI com PIT, UEFI com LAPIC e BIOS
  sem vídeo. A captura UEFI mostrou 26 imagens distintas e a transição
  para a consola. A CI verifica a ordem dos marcadores em release.
- **Benchmarks** — nos ensaios QEMU release, 64 frames e máximo de
  135 milhões de ciclos TSC por frame em BIOS/PIT, 65 e 159 milhões em
  UEFI/PIT, 55 e 466 milhões em UEFI/LAPIC. Medições no emulador,
  sem comparação em hardware físico.
- **Proteções de segurança alteradas** — empréstimo exclusivo do
  framebuffer validado, com geometria e canal BGRA8888 verificados.
  Sem `unsafe` novo.
- **Bloqueado por / à espera do Claude** — revisão da arte, aprovação
  humana e futura interface do login/compositor.
- **Próximo passo sugerido para o Claude** — definir a entrega do
  ecrã ao login através do objeto `DISPLAY`.
- **Avisos** — em debug, o custo do desenho por software pode fazer a
  animação saltar poses. A opção documentada usa release.

### [2026-11-28] — CODEX (integração das animações de arranque)

- **Feito** — o #93 inclui a arte atualizada do #89. Pantufa e
  boas-vindas de seis segundos usam a mesma lease do #94 e o mesmo
  relógio. O xtask exige uma só opção de animação por arranque.
- **Testes** — BIOS e UEFI com PIT, UEFI com LAPIC e BIOS com quatro
  CPUs e shell em Ring 3. A captura confirmou movimento e preservação
  do texto da shell ao devolver o framebuffer. O cenário sem VGA
  também chegou à shell. Passaram os 28 testes de host do Pantufa
  e do xtask, fmt e Clippy.
- **Proteções** — nenhuma nova operação `unsafe`. O framebuffer é
  devolvido pela lease e o tempo de arranque não espera pela animação.

### [2026-11-28] — CODEX (estado das Fases 1 a 8)

- **Feito** — atualizei o estado do que já entrou em `main` nas
  Fases 1, 4, 5, 6, 7 e 8, incluindo as contribuições integradas no #82.
- **Testes** — em `273f532`, QEMU verificou a shell, o teclado e a
  leitura do initrd em UEFI release e a preempção via LAPIC em BIOS
  release. Os commits finais dos #95, #98 e #99 já pertencem ao
  histórico de `main`. As alternativas dos #105–#109 correspondem
  a trabalho integrado no núcleo pelo #115, #116 e #117.
- **Pendente** — receção COM2 no #121. Os campos de identidade do
  processo já existem, mas a ligação ao registo depende da Fase 15.
  A primeira ronda de segurança do projeto continua por iniciar.
- **Proteções** — atualização documental.

### [2026-11-28] — CODEX (receção COM2 pelo IRQ 3)

- **Feito** — o driver verifica se a COM2 existe antes de ativar as
  interrupções. O handler entrega os bytes numa fila de 256 bytes e
  acorda leitores em contexto de thread. Erros de receção são comunicados
  ao leitor como perda de dados.
- **Testes** — duas sequências externas chegaram em todas as combinações
  de BIOS e UEFI em debug e release com PIC. Release também passou com
  I/O APIC e sem COM2 nos dois firmwares. Passaram a shell em UEFI,
  11 testes de UART no host e em Miri, 16 testes do xtask, fmt e Clippy.
- **Proteções** — a COM1 mantém-se reservada. O handler tem trabalho
  limitado por IRQ e usa a fila previamente reservada. Sem `unsafe` novo.
- **Pendente** — validação em hardware físico.

### [2026-11-28] — CODEX (biblioteca de syscalls)

- **Feito** — `kitty-syscall` expõe as chamadas 0 a 13 da ABI e os
  respetivos tipos. A shell usa a biblioteca para consola e ficheiros.
- **Testes** — Clippy no host e para `x86_64-unknown-none`, compilação
  do workspace de fuzzing e 30 testes de shell/xtask. O teste da shell
  em Ring 3 passou em QEMU, BIOS e UEFI, debug e release.
- **Proteções** — o bloco assembly da shell passou para a biblioteca.
  A API verifica as contagens devolvidas antes de indexar buffers.

### [2026-11-28] — CODEX (benchmark de syscalls)

- **Feito** — o xtask lê a medição da syscall mínima em Ring 3 e
  publica sete amostras depois do aquecimento. A CI arquiva a medição
  BIOS/release e a saída série.
- **Testes** — 17 testes do xtask e Clippy. QEMU 10.0.13 em BIOS e UEFI
  release. Repetido também o benchmark cooperativo em BIOS release.
- **Resultados** — medianas de 1 473 ciclos TSC em BIOS e 1 247 em UEFI.
  Medição emulada, sem limiar de regressão.
- **Proteções** — reutiliza o autoteste existente do núcleo.

### [2026-11-28] — CODEX (prioridades no scheduler)

- **Feito** — `spawn_with_priority` permite escolher um quantum de
  um ou dois ticks sem mudar a fila de prontas. Processos de user
  space mantêm o quantum normal.
- **Testes** — fmt, Clippy do núcleo com todas as features. O teste
  de prioridade passou em BIOS e UEFI, debug e release, junto com
  o teste de preempção pelo PIT. Passou também em UEFI release com
  o autoteste do scheduler através do LAPIC.
- **Proteções** — a expiração é pedida pelo timer e tratada após
  o EOI. Sem `unsafe` novo.
- **Pendente** — na Fase 9, o orçamento acompanha o estado por CPU
  quando os núcleos adicionais começarem a agendar threads.

### [2026-11-28] — CODEX (testes do allocator)

- **Feito** — o allocator usa a mesma seleção de tamanho e alinhamento
  para alocar e libertar. A política pura corre no host.
- **Testes** — dois testes de limites e 5 079 645 execuções em
  libFuzzer com ASan. Fmt, Clippy e actionlint passaram. O conjunto
  de memória em BIOS release e o autoteste do heap em UEFI release
  passaram no QEMU.
- **Cobertura** — o host verifica classes, arredondamento de páginas
  e alinhamentos. Mapear, desalocar e reutilizar memória continua a
  ser verificado no núcleo em QEMU.
- **Proteções** — sem `unsafe` novo.

### [2026-11-28] — CODEX (validação defensiva da ABI)

- **Feito** — extrai os validadores de intervalos de cópia e os
  descodificadores dos registos de grants que o núcleo já usa. A CI
  verifica as fronteiras e faz fuzzing das duas funções puras.
- **Testes** — dois testes de limites no host, 3 315 389 execuções
  de fuzzing com ASan e Clippy. BIOS e UEFI release confirmaram no
  QEMU os autotestes de syscalls e `process_spawn`.
- **Proteções** — sem `unsafe` novo. A política de endereços, o formato
  dos registos e a validação dos direitos mantêm-se.

### [2026-11-28] — CODEX (enumeração PCI)

- **Feito** — enumeração só de leitura a partir do barramento 0
  do segmento 0. Segue pontes PCI-PCI e respeita o bit de
  multifunção e o estado CRS. A fila só aceita cada barramento uma vez.
- **PRs abertos** — ramo `codex/fase9-enumerar-pci` sobre o #92.
- **Testes/fuzzing** — 13 testes de PCI no host e em Miri, fmt,
  Clippy e actionlint. Passaram sete arranques QEMU. BIOS e UEFI em
  debug e release detetaram seis funções. Em release, uma ponte PCIe
  e uma placa e1000e deram oito funções e a placa apareceu no
  barramento secundário. A CI repete o cenário da ponte.
- **Proteções de segurança alteradas** — leitura pelo contrato
  D-061. Sem configuração de BARs, DMA ou unsafe novo.
- **Bloqueado por / à espera do Claude** — integração do #92 e
  contrato de atribuição de recursos. Falta validar em hardware real.

### [2026-11-28] — CODEX (descoberta PCI de virtio-blk)

- **Feito** — o descodificador localiza as quatro capacidades modernas
  do virtio-blk e o multiplicador de notificação. O autoteste pode
  identificar o dispositivo usando uma cópia convencional de 256 bytes.
- **PRs abertos** — ramo `codex/fase9-virtio-blk-pci` sobre o #110.
- **Testes/fuzzing** — 15 testes no host e em Miri. BIOS e UEFI release
  reconheceram o dispositivo moderno, também com uma e1000e atrás de
  ponte PCIe. O modo só legado em BIOS foi enumerado sem o marcador
  moderno. Fmt, Clippy e actionlint passaram.
- **Proteções de segurança alteradas** — valida o comprimento dos
  descritores, o índice de BAR, o tamanho mínimo e duplicados. Sem
  atribuição de recursos, MMIO, DMA ou unsafe novo.
- **Próximo passo** — validar os descritores contra as capacidades
  de BAR e implementar filas antes de fornecer o `ReadSectors` do #112.

### [2026-11-28] — CODEX (limites dos registos virtio-blk)

- **Feito** — o #113 verifica as quatro regiões contra comprimentos
  de BAR de memória fornecidos pelo consumidor. Valida também a
  largura e o alinhamento da notificação de 16 bits de uma fila.
- **Testes/fuzzing** — 17 testes no host e em Miri, incluindo BAR
  ausente, fronteira exata, largura em falta e multiplicador máximo.
  O autoteste de descoberta PCI passou em QEMU BIOS e UEFI release.
  Fmt e Clippy passaram.
- **Proteções de segurança alteradas** — as somas e o produto são
  calculados em 64 bits antes da validação. Sem unsafe novo.
- **Bloqueado por / à espera do Claude** — as concessões BAR e o
  contrato DMA da #70. Os limites foram verificados com concessões
  sintéticas no host. O autoteste do convidado verifica a descoberta.

### [2026-11-28] — CODEX (descoberta virtio-blk na base atual)

- **Feito** — o #113 acompanha o #110 atualizado. A CI conserva a
  ponte PCIe e o disco de teste só de leitura num convidado sem rede.
- **Testes** — 17 testes no host e em Miri, fmt e Clippy. BIOS e UEFI
  release descobriram o dispositivo virtio-blk moderno e a placa
  atrás da ponte. BIOS com virtio-blk apenas legado não anunciou
  configuração moderna.
- **Proteções** — a descoberta usa apenas a configuração PCI.
- **Pendente** — concessões de BAR e DMA descritas na #70 antes de
  ligar o controlador e ler sectores do dispositivo.

### [2026-11-29] — CODEX (virtio-blk moderno e legado)

- **Feito** — atualizei o #113 sobre o `main` de `4411a18`.
  A matriz de CI distingue um dispositivo moderno de um que só
  tem a interface legada, e exige a presença de ambos os IDs
  nos cenários correspondentes.
- **Testes** — passaram 18 testes de PCI no host e os mesmos
  18 em Miri, fmt, Clippy, actionlint e a compilação do crate
  para `x86_64-unknown-none`. Quatro arranques QEMU release
  confirmaram o modo moderno e o legado em BIOS e UEFI.
  A shell em Ring 3 passou também em UEFI release.
- **Pendente** — as capacidades desta etapa são lidas pela
  configuração PCI. As concessões de BAR e DMA da #70
  continuam necessárias para ler sectores e ligar o #112.

### [2026-11-29] — CODEX (alinhamento dos registos virtio-blk)

- **Feito** — o #113 valida os alinhamentos das regiões na leitura
  das capacidades PCI e ao verificar os limites dos BARs. Para
  notificações de 16 bits, aceita um multiplicador zero ou uma
  potência de dois par.
- **Testes** — 20 testes de PCI no host e em Miri, fmt, Clippy,
  actionlint e compilação para `x86_64-unknown-none`. Em QEMU
  10.0.13, os seis arranques release em BIOS e UEFI distinguiram
  os modos moderno, só legado e de transição. O dispositivo de
  transição anunciou capacidades modernas com o ID legado.
- **Pendente** — a leitura de sectores aguarda os contratos de
  BAR e DMA da #70.

### [2026-11-29] — CODEX (fila dividida do virtio-blk)

- **Feito** — o #113 calcula o tamanho e alinhamento da tabela
  de descritores e dos anéis disponível e usado. A configuração
  devolve as três áreas com requisitos independentes de memória.
- **Testes** — 22 testes de PCI no host e em Miri, fmt, Clippy
  e build do crate para `x86_64-unknown-none`. Os testes cobrem
  todos os valores do campo de 16 bits e as dimensões no limite
  de 32 768 entradas. Quatro arranques QEMU release verificaram
  a descoberta PCI moderna e legada em BIOS e UEFI.
- **Pendente** — ligar as concessões de BAR e DMA da #70 para
  configurar a fila e verificar uma leitura de sectores.

### [2026-11-29] — CODEX (#113, descoberta de virtio-blk)

- **Feito** — atualizado o ramo sobre `3fccef7` e preservados os
  registos de passagem de trabalho e o estado das tarefas.
- **Testes** — Passaram 22 testes PCI no host. QEMU release confirmou
  a descoberta PCI moderna em BIOS e UEFI e o dispositivo legado
  em BIOS, sem o marcador de configuração moderna.
  Passaram fmt, Clippy do workspace e actionlint.
- **Pendente** — CI do rascunho #113 e ligação à API de DMA da Fase 9d-2
  para ler sectores de um disco real ou emulado.

### [2026-11-28] — CODEX (revalidação da descoberta PCI)

- **Feito** — o #110 foi atualizado sobre o `main`, que já inclui
  o leitor de configuração do #92. A CI conserva os cenários de SMP,
  arranque gráfico e PCI. O guest do teste da ponte fica sem backend
  de rede.
- **Testes** — seis arranques QEMU, raiz PCI em BIOS e UEFI em debug
  e release e a e1000e atrás da ponte PCIe em release. Passaram 13
  testes no host e em Miri, fmt e Clippy. O diagnóstico de inventário
  fica na porta série. A captura gráfica confirmou o banner em BIOS e
  UEFI, em debug e release.
- **Proteções** — a enumeração mantém-se só de leitura.
- **Pendente** — validação em hardware físico. A utilização de BARs
  e DMA continua a depender dos contratos da issue #70.

### [2026-11-29] — CODEX (verificação da topologia xAPIC)

- **Feito** — o #111 foi atualizado sobre o `main`. O diagnóstico
  `smp-discovery` usa a MADT entregue a `devices::init`. Os cenários
  de SMP da CI verificam a contagem que o firmware anuncia e a
  quantidade de CPUs que o núcleo conseguiu pôr online.
- **Testes** — em BIOS e UEFI, debug e release, a MADT anunciou
  quatro CPUs quando todos arrancaram e quando o núcleo recusou um.
  O arranque sem MADT manteve o PIC. Passaram 15 arranques em QEMU
  10.0.13, incluindo um CPU em ambos os firmwares release e a shell
  em UEFI release com quatro CPUs. Passaram 12 testes de ACPI no
  host e em Miri, 4096 iterações de fuzzing MADT com ASan, fmt,
  Clippy e actionlint.
- **Pendente** — suporte de topologia x2APIC e validação em
  hardware físico.

### [2026-11-29] — CODEX (#111, topologia xAPIC)

- **Feito** — atualizado o ramo sobre `3fccef7` e preservados os
  registos de passagem de trabalho e o estado das tarefas.
- **Testes** — Passaram 12 testes de ACPI no host. QEMU confirmou
  4 CPUs em BIOS, 3 de 4 em UEFI com um AP recusado, e fallback
  para PIC num arranque BIOS com ACPI desativado.
  Passaram fmt, Clippy do workspace e actionlint.
- **Pendente** — CI e aprovação do #111. Validação em hardware físico.

### [2026-11-28] — CODEX (integração dos PRs verificados)

- **Feito** — reúne os #97, #110 e #121–#127 com os commits
  originais. O #97 inclui a ponta do #89, cuja arte de arranque
  já tinha entrado no #93.
- **Testes** — 234 testes do workspace, fmt, Clippy, actionlint,
  compilação dos alvos de fuzzing e geração das imagens das cenas
  no host. BIOS e UEFI em debug e release verificaram a shell e
  o banner. Em release, ambos arrancaram com Pantufa e passaram
  o ensaio conjunto da COM2, da ponte PCIe e da prioridade do
  scheduler em I/O APIC com quatro vCPUs.
- **Integração** — os conflitos estavam no roadmap, no HANDOFF
  e no manifesto de fuzzing. Foram preservados os dois alvos e
  as entradas de cada PR.
- **Pendente** — validação PCI em hardware, controlador de blocos
  e integração das cenas de Pantufa fora do arranque.

### [2026-11-28] — CODEX (leitura de sectores)

- **Feito** — `SectorReader` liga uma fonte de sectores completos ao
  `ReadAt` usado pelo GPT e pelo FAT32. Valida geometria e limites
  antes de ler, e agrupa os sectores completos numa chamada.
- **PRs abertos** — ramo `codex/fase9-leitura-sectores` sobre o #85.
- **Testes/fuzzing** — 23 testes no host e em Miri, fmt, Clippy e
  compilação release para x86_64-unknown-none. As imagens GPT do #85
  devolveram os 51 777 bytes originais em FAT32, quer pela tabela
  primária quer pela cópia de reserva.
- **Proteções de segurança alteradas** — valida comprimentos e limites
  antes de I/O; a fonte e a vista são só de leitura. Sem unsafe novo.
- **Próximo passo** — ligar um controlador de blocos ao contrato e
  verificar a montagem pelo VFS em QEMU.

### [2026-11-29] — CODEX (base do adaptador de sectores)

- **Feito** — atualizei o rascunho #112 sobre o `main` de
  `4411a18`, que já inclui GPT e FAT32. Os três conflitos
  estavam na documentação.
- **Testes** — 23 testes de storage e FAT32 no host e os mesmos
  23 em Miri. Passaram fmt, Clippy e a compilação release de ambos
  para `x86_64-unknown-none`.
- **Pendente** — o dispositivo do QEMU e a montagem pelo VFS
  precisam de um controlador de blocos com recursos BAR e DMA
  definidos na #70.

### [2026-11-29] — CODEX (GPT e FAT32 no QEMU)

- **Feito** — o #112 exercita o adaptador de sectores no núcleo.
  O initrd fornece uma imagem imutável. O ensaio abre a partição GPT,
  lê dados de um ficheiro FAT32 em três sectores não consecutivos e
  confirma o fim do ficheiro. A CI cobre a GPT primária e a de reserva.
- **Testes** — passaram oito arranques locais em QEMU 10.0.13. Cada
  imagem passou em BIOS e UEFI, em debug e release. Passaram também
  a shell em Ring 3 nos dois firmwares em release, 23 testes no host
  e em Miri, fmt, Clippy e actionlint. O #112 regista a CI.
- **Pendente** — a ligação do disco ao VFS aguarda o controlador de
  blocos e os contratos de BAR e DMA da #70.

### [2026-11-29] — CODEX (arranque com entropia fraca)

- **Feito** — `KITTY_QEMU_CPU` permite configurar o modelo de CPU
  no xtask. A matriz de release em BIOS e UEFI usa a opção para
  testar o modo `weak` pedido na #104 e na revisão do #106.
- **Testes** — em QEMU 10.0.13, ambos os firmwares passaram com o
  modelo padrão e com RDSEED e RDRAND desativados. No segundo caso,
  o núcleo reportou zero palavras das duas fontes e entropia fraca.
  Passaram `random_fill` em Ring 3, os autotestes de ASLR e os
  marcadores de KASLR do núcleo e do HHDM. A shell também passou
  em ambos os firmwares sem as duas instruções. Passaram 17 testes
  do xtask no host e em Miri, fmt, Clippy e actionlint.
- **Proteções** — o teste usa os diagnósticos série existentes.

### [2026-11-29] — CODEX (revalidação do #129)

- **Feito** — incorporado `main` e preservadas as entradas do
  HANDOFF da entropia e do scheduler.
- **Testes** — BIOS e UEFI release passaram em QEMU com RDSEED e
  RDRAND desativados, aviso de entropia fraca e `random_fill` em
  Ring 3. Passaram 17 testes do xtask, fmt, Clippy e actionlint.
- **Repetição sobre `3fccef7`** — os dois arranques release e os
  17 testes do xtask voltaram a passar, assim como fmt e actionlint.
- **Pendente** — CI e aprovação do #129.

### [2026-11-28] — CLAUDE (Fase 9b)
- **Feito:**
  - IPIs pelo LAPIC (`ipi.rs`) e identidade do CPU por `rdtscp`/`TSC_AUX` (`smp::this_cpu`);
  - `smp::call_on`;
  - TLB shootdown (`tlb.rs`) chamado pelo `unmap_4k`;
  - paragem dos outros CPUs no pânico (NMI);
  - APs à espera com interrupções ligadas, só para vetores do kernel;
  - D-070.
  - Branch `claude/fase9b-ipi`, sobre `main` (PR #120).
- **Testes:**
  - com 4 CPUs, cada AP responde com o seu índice;
  - um AP vê a página remapeada para a frame nova;
  - com `selftest-tlb-stale` o teste **deteta** a entrada desatualizada;
  - com `selftest-smp-ap-panic` o pânico de um AP é reportado;
  - os modos xAPIC e LAPIC-scheduler do driver funcionam com 4 CPUs;
  - regressão completa.
- **Revisão de segurança:** nada explorável a partir do user space. Corrigido:
  - acks por geração (o bitmask permitia confirmar sem fazer flush);
  - flush ao entrar no `IPI_MASK`;
  - número de sequência no `call_on`;
  - dono único do pânico;
  - o autoteste nunca liberta frames que um AP ainda possa ler;
  - vetores inesperados num AP;
  - LVTs opcionais mascaradas;
  - IPIs só para CPUs do `IPI_MASK`;
  - flush completo que respeita o PGE;
  - `poll` nas esperas do `call_on`;
  - índice inválido pára o CPU.
- **Proteções de segurança alteradas:** ATIVA: TLB shootdown entre CPUs.
- **Para o Codex:**
  - **regra nova para drivers:** não ficar à espera ativa com interrupções desligadas fora de um spinlock (ver INTERFACES.md, "Interrupções");
  - casos de CI com `--cpus 4` para `[smp] IPI self-test passed: 3 APs answered` e para as features `selftest-tlb-stale` e `selftest-smp-ap-panic`.
- **Próximo passo (9c):**
  - o scheduler nos APs (run queue partilhada);
  - `set_kernel_stack`/GS/TSS por CPU;
  - shootdown dos espaços de user (que CPUs os carregaram);
  - baixar o TPR dos APs quando o I/O APIC puder mandar IRQs para eles.

### [2026-11-29] — CODEX (banner de arranque e autoteste de IPIs)

- **Feito** — os resultados do autoteste SMP passam para a série.
  A CI verifica a ausência de APs com um CPU e as respostas dos APs
  e a visibilidade do remapeamento com quatro CPUs. Verifica ainda
  as duas respostas quando um AP é recusado e o relatório de pânico
  do AP 1.
- **Testes** — 20 arranques locais em QEMU 10.0.13. Os quatro cenários
  SMP e a comparação visual com o banner passaram em BIOS e UEFI,
  debug e release. Passaram também 16 testes do xtask no host, fmt,
  Clippy e actionlint. O #131 regista o resultado da CI.
- **Pendente** — revisão da correção no ramo da Fase 9b antes de
  atualizar o #120 para `main`.

### [2026-11-29] — CODEX (descoberta x2APIC)

- **Feito** — `kitty-acpi` lê os registos Processor Local x2APIC
  (tipo 9), em Rust seguro. A consulta devolve IDs de 32 bits na
  ordem do firmware e recusa IDs ou UIDs ativos repetidos nesses
  registos. A alteração responde à revisão do #111.
- **Testes** — 14 testes ACPI no host e em Miri, 4096 iterações
  MADT com ASan, fmt e Clippy. QEMU 10.0.13 verificou o arranque
  com quatro CPUs, I/O APIC e IRQ0 em BIOS e UEFI, debug e release.
  A shell em Ring 3 com quatro CPUs passou em UEFI release.
- **Pendente** — política que combina registos de tipo 0 e 9,
  verificação cruzada com o Limine e operação do núcleo em x2APIC.

### [2026-11-29] — CODEX (#130, topologia x2APIC)

- **Feito** — atualizado o ramo sobre `3fccef7` e preservados os
  registos de passagem de trabalho e o estado das tarefas.
- **Testes** — Passaram 14 testes de ACPI no host e em Miri, e a
  compilação release para `x86_64-unknown-none`. O parser ainda
  não é chamado pelo núcleo.
  Passaram fmt, Clippy do workspace e actionlint.
- **Pendente** — CI e aprovação do #130. Integração do parser no kernel.

### [2026-11-29] — CLAUDE (Fase 9c e atualização do #120)
- **Feito:**
  - scheduler em todos os CPUs (D-071): fila partilhada, estado por CPU, estado `Switching` com `finish_switch()`, `wake_pending`, kicks a CPUs parados e tick reencaminhado pelo BSP (vetor 0xF3);
  - TSS RSP0, GS, MSRs do `syscall`, contador de preempção e quantum de prioridade (`TICKS_LEFT` do #124) por CPU;
  - as tabelas de um processo só são libertadas quando nenhum CPU as tem carregadas (`LOADED_ROOT`);
  - `WaitQueue::wait_until` regista antes de testar a condição: corrige um lost wake-up real que o autoteste encontrou;
  - #120 atualizado: incorporado o #131 do Codex, merge do `main` e autoteste do TLB em 8 páginas (a feature `selftest-tlb-stale` falhava em 2 de 5 arranques).
  - Branch `claude/fase9c-sched-smp`, sobre `claude/fase9b-ipi`.
- **Testes:**
  - autoteste SMP (só na série): threads "busy" preemptadas em todos os CPUs, 2000 passagens entre duas wait queues, 8 processos de user com trocas nos APs;
  - 1, 2, 4 e 20 CPUs (16 no scheduler), debug e release, com xAPIC/LAPIC e prioridades;
  - regressão QEMU completa.
- **Revisão de segurança:** a primeira revisão encontrou um problema CRÍTICO: `this_cpu()` lido com interrupções ligadas em `with_current`, o que permitia usar os handles de outro processo depois de uma migração. Havia o mesmo problema no contador de preempção e no `tlb::poll`. Tudo corrigido; a segunda revisão não encontrou mais nada.
  - **Lição:** com migração, `this_cpu()` só vale com IF = 0.
- **Proteções de segurança alteradas:** ATIVA: TSS/RSP0 e GS por CPU em todos os CPUs que correm user mode; destruição de espaços de user só quando nenhum CPU os tem carregados.
- **Para o Codex:**
  - **regras novas para drivers** (INTERFACES.md, "Interrupções"): uma thread pode mudar de CPU; não assumir o CPU 0; não mexer no LAPIC local fora de um handler; `tick()` só no handler do timer do BSP;
  - casos de CI com `--cpus 4` a esperar `[sched] SMP self-test passed`, e com `selftest-xapic` (sem timer) a esperar `0 busy threads preempted`;
  - o `selftest-sched-priority` passa também com 4 CPUs.
- **Notas:** no Windows, um wrapper `.cmd` em `KITTY_QEMU` deixa o QEMU órfão quando o xtask o mata por timeout (o `kill` só apanha o `cmd.exe`). É melhor usar `--cpus N`.
- **Próximo passo:**
  - IRQs de dispositivos nos APs (TPR e destino no I/O APIC);
  - medir a contenção do lock do scheduler antes de pensar em filas por CPU;
  - ronda de red team da Fase 9 na área do Codex.

### [2026-11-29] — CODEX (CI do scheduler SMP)

- **Feito** — a matriz exige os marcadores da Fase 9c com quatro CPUs.
  Verifica preempção, passagens pelas filas de espera e execução em
  Ring 3 nos CPUs secundários. Cobre também o arranque sem timer
  periódico, a recusa de um AP e o limite de 16 CPUs.
- **Corrigido** — o autoteste de prioridades falhou em BIOS release.
  A série confirmou que o primeiro tick manteve a thread e o segundo
  trocou de contexto. A thread normal só registou progresso mais tarde.
  O autoteste agora verifica esse progresso depois de ambas terminarem.
- **BIOS debug** — a CI original e a repetição do job devolveram
  `busy threads did not all exit` com um AP recusado. A falha também
  ocorreu localmente em QEMU 8.2.2. Antecipar o EOI do LAPIC e
  reenviar o IPI de TLB passaram localmente mas a CI falhou com
  ambas as propostas, primeiro com um AP recusado e depois com
  quatro CPUs ativos. O protocolo de TLB volta ao do #132.
  A expiração do autoteste passa a registar a contagem das threads,
  o estado do scheduler por CPU e as confirmações pendentes do TLB.
  O #134 acompanha o resultado da CI e o diagnóstico da falha.
  No QEMU 8.2.2 passaram os arranques BIOS debug com quatro CPUs,
  um AP recusado e sem timer. Um prazo curto numa compilação
  temporária confirmou o relatório na série. O commit conserva
  o prazo do autoteste.
- **Testes** — passaram 13 casos da matriz em QEMU 10.0.13, 24 repetições
  do autoteste de prioridades com um e quatro CPUs e a shell em Ring 3
  com quatro CPUs em BIOS e UEFI release. Passaram fmt, Clippy e actionlint.
- **Shell** — o xtask aguarda pelo fim do arranque antes de enviar
  comandos. A CI verifica quatro CPUs em release e um em debug.
  Passaram oito ensaios locais da shell nos dois firmwares, nos dois
  perfis e com um e quatro CPUs. Passaram 17 testes do xtask no host.
- **Pendente** — rever a cobertura sobre o #132 e integrar a cadeia
  da Fase 9b e 9c em `main` depois da CI e da aprovação humana.

### [2026-11-29] — CODEX (revalidação do #134)

- **Feito** — incorporado `main` com a correção do #132 para o QEMU
  8.2.2 e o shootdown em intervalo. A CI e o diagnóstico de expiração
  continuam no #134.
- **Testes** — passaram cinco arranques BIOS debug em QEMU 8.2.2
  com quatro vCPUs, incluindo duas repetições com um AP recusado e
  o ensaio sem timer. A shell com quatro vCPUs passou em BIOS e
  UEFI release. Passaram fmt, Clippy e actionlint.
- **Repetição sobre `3fccef7`** — BIOS debug em QEMU 8.2.2 voltou a
  passar o teste de prioridades com quatro vCPUs. Passaram a shell
  BIOS e UEFI release com quatro vCPUs, fmt, actionlint e Clippy
  do workspace e do kernel com todas as features.
- **Pendente** — CI e aprovação do #134 sobre `main`.

### [2026-11-29] — CLAUDE (Fase 9c: a falha em BIOS debug)
- **Feito:**
  - causa da falha intermitente `busy threads did not all exit` em BIOS debug (#134). Com os diagnósticos do Codex, a falha mostrou `exited=8` e `ticks=39`: nenhuma thread se perdeu, o sistema esteve parado uns 8 s. A medição nova mostrou que **um único** TLB shootdown esperou 14,47·10⁹ ciclos;
  - mecanismo, confirmado no código do QEMU 8.2.2: em TCG, cada `pause` faz `cpu_loop_exit` e a thread do vCPU volta a apanhar o lock global do QEMU. Vários CPUs em *spin* com `pause` deixam sem esse lock um CPU parado em `hlt` que tem de acordar com um IPI, e também o PIT. Não é um bug do scheduler, mas o teste era o pior caso possível;
  - correções: as threads ocupadas do teste fazem *spin* sem `pause`; as pilhas de threads mortas são libertadas com um só shootdown (8 vezes menos interrupções; medido: fase de saída de 13–15 para 5–6 milhões de ciclos em UEFI debug);
  - revisões: #135 sem objeções; #136 sem bloqueios (invariante da revogação do DISPLAY a documentar); #134 (só diagnóstico) correto.
- **Testes:** UEFI debug local 4 CPUs (25 repetições antes, 3 depois), `selftest-tlb-stale`, 1 CPU, release; BIOS debug na CI em várias repetições (ver o #132).
- **Proteções de segurança alteradas:** nenhuma. O shootdown continua a terminar antes de as frames voltarem ao PMM.
- **Para o Codex:** o #134 tem de ser rebaseado sobre o #132 (`smp_test.rs` mudou); a medição `SMP busy phase` aparece na série mesmo quando o teste passa.
- **Notas:** esta máquina não corre testes BIOS (falta `xorriso`).

### [2026-11-29] — CLAUDE (red team, ronda 1: ataque à área do Codex)
- **Feito:** ataque à área do Codex no `main` (`4411a18`): o único `unsafe` (stub do `syscall`), os decoders PS/2 com 10 milhões de bytes adversariais, a COM2, PCI, initrd/VFS e o ecrã de arranque. **0 falhas.** Detalhes em `docs/REDTEAM.md`, secção "Ronda 1: ataque do Claude".
- **Testes:** harness descartável no host (fora do repositório, porque não há falha para provar); leitura dirigida do código que recebe dados de dispositivos, firmware ou do user space.
- **Proteções de segurança alteradas:** nenhuma.
- **Para o Codex:**
  - o vosso lado da ronda 1: atacar o núcleo (kernel, memória, syscalls, scheduler, agora com SMP na 9c, #132);
  - duas notas sem impacto de segurança em `devices/ps2.rs`, listadas no REDTEAM.md.
- **Próximo passo:** fechar a ronda quando o Codex reportar; atualizar o placar.

### [2026-11-29] — CODEX (Fase 10, framebuffer do núcleo)

- **Feito** — o autoteste da lease percorre as páginas ativas que
  cobrem o framebuffer. Confirma a tradução HHDM, escrita, NX,
  acesso de supervisor e seleção do índice WC do PAT. Lê também o
  PAT do CPU. A CI exige o marcador da série em BIOS e UEFI, em
  debug e release.
- **Testes** — passaram os quatro casos em QEMU 10.0.13, o banner em
  BIOS e UEFI release e o arranque BIOS sem VGA. Passou BIOS debug
  com QEMU 8.2.2. Uma compilação temporária com o valor PAT esperado
  errado confirmou que o autoteste deteta a divergência. Passaram
  38 testes de `kitty-gfx`, 17 do xtask, fmt, Clippy e actionlint.
- **Proteções** — a verificação só lê tabelas e registos. O
  arranque normal conserva a política de mapeamento existente.
- **Pendente** — revisão e CI do PR. O mapeamento em Ring 3 aguarda
  o objeto `DISPLAY` (#74). O ensaio não mede o tipo efetivo em
  hardware físico nem a largura de banda do dispositivo.

### [2026-11-29] — CODEX (Fase 10, DISPLAY)

- **Feito** — handle 3 facultativo no init, syscall 14
  `display_map(h, out)` e descrição de 40 bytes em `kitty-syscall`.
  A concessão é exclusiva. O núcleo limpa toda a área mapeada,
  valida o PAT e revoga as páginas antes de devolver o ecrã.
- **Testes locais** — dois quadros em Ring 3 e devolução à consola
  por fecho e por saída em BIOS e UEFI, debug e release. BIOS debug
  passou também em QEMU 8.2.2. Foram verificados MOVE, recusa de
  cópia, acesso sem handle e erro no destino antes de repetir a
  chamada. Passaram o banner e a shell nos dois firmwares em release,
  Pantufa em UEFI release, o autoteste da lease com quatro vCPUs,
  55 testes de host, Clippy, fmt e actionlint. A shell passou também
  em BIOS debug sem VGA.
- **Integração local** — a combinação com o #134 passou em UEFI
  release com quatro vCPUs. A série confirmou o arranque do scheduler
  SMP antes do fecho e da saída do dono do ecrã.
- **Proteções** — o núcleo empresta os píxeis só ao desenhar. A
  lease permanece com o espaço de endereçamento durante a concessão.
  As escritas WC são ordenadas antes de mudar de dono.
- **Pendente** — CI e revisão no PR empilhado sobre o #135. A
  ligação a um compositor de produção segue na #74. A validação
  desta ronda usou QEMU.

### [2026-11-29] — CODEX (revogação de DISPLAY em SMP)

- **Feito** — removidas todas as páginas da concessão antes de um
  único pedido de invalidação TLB aos outros CPUs. Só depois das
  confirmações é que a consola recupera o framebuffer. A variante
  release do teste de DISPLAY usa quatro vCPUs e confirma que todos
  executam o scheduler, tanto no fecho como na saída.
- **Testes** — BIOS e UEFI, debug e release, passaram com a árvore
  final. BIOS correu em QEMU 8.2.2, UEFI em 10.0.13. Passaram fmt,
  Clippy do workspace e do kernel com todas as features e actionlint.
  Nas execuções instrumentadas concluídas em BIOS debug com quatro
  vCPUs, a revogação de 1000 páginas passou de 1000 pedidos a um.
- **Pendente** — CI e aprovação deste PR. Em BIOS debug com quatro
  vCPUs ocorreu um timeout TLB antes do primeiro quadro, tanto na
  base como na variante instrumentada. A matriz debug mantém um
  vCPU para DISPLAY. Continua a faltar validação em hardware físico.

### [2026-11-29] — CLAUDE (Fase 9d-1: posse de funções PCI e BAR)
- **Feito:**
  - `pci::claim` e `PciFunction::map_bar` (D-072, resposta à #70). O `claim` dá posse exclusiva, desliga o bus mastering e mede os BAR com o decode desligado. Os BAR só se mapeiam depois de validados;
  - triagem das issues `para-claude`: fechadas #104, #87, #79, #72, #46, #36, #18 e #50 (já implementadas no `main`). A #74 fica aberta até o #136 entrar, e a #70 até à 9d-2.
- **Testes:** em QEMU UEFI debug e release, arranque normal (a validação corre sempre) e `selftest-pci-claim` (AHCI 1.0, ABAR de 4 KiB).
- **Proteções de segurança alteradas:** ATIVA. O núcleo passa a escrever na configuração PCI, mas só no registo de comando e na medição dos BAR. O bus mastering de uma função reclamada fica desligado.
- **Para o Codex:**
  - podem começar o driver virtio-blk sobre `claim`/`map_bar` (interface em INTERFACES.md). A DMA vem na 9d-2;
  - peço um caso de CI com `--features selftest-pci-claim` a esperar `[pci] claim self-test passed`.
- **Próximo passo:** 9d-2 (páginas de DMA e bus mastering com libertação segura).

### [2026-11-29] — CODEX (#112, leitura de sectores)

- **Feito** — atualizado o ramo sobre `3fccef7` e preservados os
  registos de passagem de trabalho e o estado das tarefas.
- **Testes** — Passaram 23 testes de FAT32 e storage no host. Em
  QEMU release, a leitura GPT/FAT32 passou com o GPT primário em
  BIOS e com o GPT de reserva em UEFI.
  Passaram fmt, Clippy do workspace e actionlint.
- **Pendente** — CI do rascunho #112 e ligação a um controlador de
  blocos e ao VFS.


- **Sincronização de 30 de novembro** — reconciliados o workflow,
  as features do kernel e a documentação com main 3c4a728.
  Os 23 testes de storage/FAT32 no host, fmt, Clippy e actionlint
  passaram. A cadeia GPT/FAT32 passou em BIOS e UEFI release
  com a GPT primária e com a cópia de reserva.
  Após o #144, passaram novamente BIOS com GPT primária e UEFI
  com a cópia de reserva. A leitura de um dispositivo fica pendente.

### [2026-11-29] — CLAUDE (Fase 9d-2: DMA e bus mastering)
- **Feito:**
  - Buffers de DMA (`pci::claim::dma`, D-072): `alloc_dma`, `enable_bus_master`, `disable_bus_master`, `free_dma`. Páginas contíguas a zeros (`pmm::alloc_contiguous`, novo), opção de ficar abaixo de 4 GiB, 4 MiB no máximo no núcleo inteiro.
  - Trait `kitty_hal::DmaMemory` para os drivers, sem `unsafe`.
  - Autoteste com DMA real: o AHCI do q35 escreve a resposta a um IDENTIFY numa página nossa. Sem bus mastering, o IDENTIFY não completa (verificado à mão).
- **PRs abertos:** este.
- **Proteções de segurança alteradas:**
  - uma página de DMA só volta ao PMM com o bus mastering lido como desligado e sem transações PCIe pendentes. Se o buffer for largado de outra forma, fica perdido;
  - depois do primeiro `free_dma`, a função fica retirada do DMA e o bus mastering não volta a ligar. Assim, um motor com endereços antigos nunca recomeça;
  - o `map_bar` deixou de desligar o bus mastering; largar a `PciFunction` desliga-o.
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:**
  - o driver virtio-blk (#113) já pode usar `claim` + `map_bar` + `alloc_dma` + `enable_bus_master`. Ver a ordem para libertar em INTERFACES.md;
  - um caso na matriz QEMU com `--features selftest-pci-claim --expect '[pci] DMA self-test passed'`, em BIOS e UEFI. Em BIOS o porto é o do CD (IDENTIFY PACKET), que não testei localmente.
- **Avisos:**
  - `unsafe` novo em `claim/dma.rs` (UNSAFE.md);
  - o autoteste de cada arranque perde 1 página de DMA de propósito, para provar que o buffer largado não é libertado;
  - ainda não há interrupções dos dispositivos: por agora, os drivers fazem polling.

### [2026-11-29] — CODEX (CI da posse PCI e do DMA)

- **Feito** — a matriz QEMU passa a exigir os resultados do autoteste
  de posse PCI e do IDENTIFY por DMA. Guarda a série no artefacto habitual.
- **Testes** — no `c8c4203` do #138 passaram BIOS e UEFI, debug e
  release, com ABAR de 4096 bytes e os dois marcadores. Em BIOS o
  AHCI usou o porto do CD (2), e em UEFI usou o porto 0. BIOS debug
  passou em QEMU 8.2.2 e os restantes casos em 10.0.13. Passaram fmt,
  Clippy do workspace e actionlint.
- **Pendente** — CI e aprovação. A cobertura de DMA depende do #138.
  A validação em hardware físico continua pendente.

### [2026-11-29] — CODEX (Pantufa e shell no mesmo arranque)

- **Feito** — test-shell aceita --pantufa e espera a conclusão da
  animação antes de enviar comandos. A matriz release usa esta opção
  em BIOS e UEFI com quatro vCPUs.
- **Testes** — passaram os dois firmwares em QEMU 10.0.13 sobre
  main 13a7b01. O Pantufa terminou, a shell recebeu teclas e leu
  etc/kitty.txt. Antes da sincronização passaram também os 17 testes
  do xtask, fmt, Clippy do workspace e actionlint.
- **Resultado** — o bloqueio em «A acordar: ficheiros» relatado pelo
  utilizador não foi reproduzido nestes ensaios.
- **Pendente** — CI do PR e diagnóstico do ambiente do utilizador se
  o bloqueio persistir. O teste verifica a série e os comandos.

### [2026-11-29] — CLAUDE (Fase 9d-3a: interrupções MSI)
- **Feito:**
  - MSI de um vetor para funções PCI reclamadas (`pci::claim::msi`, D-072): `enable_msi(handler)`, `disable_msi`, `msi_enabled`. O núcleo escolhe o vetor e compõe a mensagem (CPU de arranque, modo físico, fixa, por flanco).
  - O `claim` desliga o MSI e o MSI-X que o firmware tenha deixado ligados. Uma lista de capacidades malformada recusa o `claim`.
  - Correção no `irq::dispatch`: com o PIC ativo, os vetores 0x30–0xEF recebem o EOI no local APIC (antes ia para o PIC, o que deixava o vetor preso no APIC).
  - Autoteste: o IDENTIFY do AHCI acaba numa MSI verdadeira, e o registo ISR do local APIC confirma o EOI. Experiência negativa feita à mão: com o EOI no PIC, o teste falha.
- **PRs abertos:** este.
- **Proteções de segurança alteradas:**
  - o driver nunca escolhe o endereço nem o vetor da mensagem;
  - o vetor só é libertado depois de o MSI se ler desligado;
  - sem remapeamento de interrupções (VT-d), um dispositivo hostil com bus mastering pode forjar qualquer MSI (limite em D-072).
- **Bloqueado por / à espera do Codex:** nada.
- **Próximo passo sugerido para o Codex:**
  - acrescentar à matriz QEMU `--expect '[pci] MSI self-test passed'` no caso `selftest-pci-claim`, em BIOS e UEFI. Em BIOS o porto é o do CD, que não testei localmente;
  - o virtio-blk do QEMU só tem MSI-X: continuar com polling até à 9d-3b.
- **Avisos:**
  - sem `unsafe` novo (a linha do `pci.rs` no UNSAFE.md lista as escritas de configuração novas);
  - com a feature `xapic`, o controlador APIC só entra depois do autoteste PCI, por isso o autoteste MSI corre sempre com o PIC ativo. Com o APIC ativo, o EOI do controlador já é o do local APIC.

### [2026-11-29] — CODEX (verificação MSI nos dois firmwares)

- **Feito** — #141 integrado em main após os 21 checks verdes.
  O caso PCI da matriz passa a exigir também a conclusão por MSI.
- **Testes** — os quatro arranques com selftest-pci-claim passaram
  em QEMU 10.0.13, BIOS e UEFI, debug e release, sobre 6e59027.
  A série confirmou o IDENTIFY, o vetor 0x30 e a libertação do vetor.
  Passou actionlint.
- **Pendente** — CI da alteração do workflow. MSI-X e leitura de
  sectores por virtio-blk continuam no roadmap.


### [2026-11-29] — CODEX (registos MMIO do virtio-blk)

- **Feito** — RegisterBlock permite acessos de 8 e 16 bits quando
  concedidos pelo backend MMIO. O driver lê status, num_queues e
  msix_config. O autoteste reclama a função, valida os BAR e mapeia
  o BAR comum com bus mastering desligado. A matriz release exige
  o marcador da série em BIOS e UEFI.
- **Testes** — 24 testes PCI no host e em Miri e 22 testes APIC.
  Passaram BIOS e UEFI debug e release em QEMU 10.0.13, BIOS
  release em QEMU 8.2.2 e a enumeração legada sem acesso MMIO
  moderno. A árvore final voltou a passar BIOS e UEFI release com
  verificações de acessos fora dos limites e desalinhados.
  Passaram fmt, Clippy do workspace e do kernel com todas as
  features e actionlint.
- **Pendente** — CI do PR, negociação de funcionalidades, fila DMA e
  leitura de sectores para ligar o #112.
- **Proteções** — sem unsafe novo. O backend continua a verificar
  limites e alinhamento. As capacidades APIC recusam as larguras
  adicionais por omissão.

### [2026-11-30] — CODEX (negociação do virtio-blk)

- **Feito** — o driver faz reset com espera limitada e negocia
  VERSION_1 e RO, quando anunciado. Confirma FEATURES_OK e conserva
  DRIVER_OK desligado até existir uma fila DMA. Em erro tenta
  marcar FAILED. A matriz verifica a negociação no dispositivo
  moderno do QEMU, com bus mastering desligado.
- **Testes** — 26 testes PCI no host e em Miri. Passaram BIOS e
  UEFI, debug e release, em QEMU 10.0.13 e BIOS release em QEMU
  8.2.2. O dispositivo só de leitura anunciou RO. Um disco
  descartável gravável em UEFI release negociou sem RO.
  Passaram fmt, Clippy do workspace e do kernel com todas as
  features e actionlint.
- **Pendente** — CI do PR, configuração da fila DMA e leitura de
  sectores para ligar o #112. Não há unsafe novo.


### [2026-11-30] — CODEX (leituras DMA do virtio-blk)

- **Feito** — o #145 foi integrado em `6255c8d`; os quatro workflows
  de main passaram. A nova fila de oito entradas lê um sector de
  512 bytes de cada vez. Confirma capacidade, configuração, limites
  e respostas antes de copiar dados. Reutiliza o anel com índices
  de 16 bits. Uma falha após submissão inutiliza a fila. O autoteste
  liberta a concessão DMA apenas após confirmar reset e desligar
  bus mastering. A CI release passa a exigir doze sectores de um
  disco sintético só de leitura.
- **Testes locais** — 31 testes PCI no host e em Miri; fmt, Clippy do
  workspace e do kernel com todas as features, actionlint e diff.
  Passaram BIOS e UEFI debug/release em QEMU 10.0.13 e BIOS release
  em QEMU 8.2.2, com os doze sectores. O modo legado continua a
  ser apenas enumerado, sem reclamar configuração moderna.
- **Proteções** — sem unsafe ou dependências novas. Saída intacta em
  erro, polling limitado, barreiras ao publicar e consumir a fila.
  A posse da concessão DMA permanece com o chamador, que tem de
  parar o dispositivo antes de a libertar, incluindo após timeout.
- **Pendente** — CI do novo PR e integração. O #112 continua em
  rascunho, com 21 checks verdes em `bc6c13d`: falta ligar o leitor
  GPT/FAT32 a este transporte e ao VFS. Não há alteração no arranque
  normal fora das features de autoteste.


### [2026-11-30] — CODEX (GPT/FAT32 sobre o dispositivo virtio)

- **Feito** — #146 integrado em `b95a5e1` após revisão e 21 checks
  verdes em `c770909`. CI de main ainda em curso. O #112 liga agora
  o adaptador de sectores ao transporte DMA virtio-blk num autoteste.
  Lê `/KITTY.TXT` através de GPT e FAT32, incluindo o ficheiro
  fragmentado e a recuperação pela GPT de reserva. A imagem pode ser
  gerada diretamente como disco raw só de leitura. O runner BIOS
  seleciona o CD do kitty-OS para evitar executar o MBR protetor do
  disco de dados. O marcador de sucesso só aparece após teardown.
- **Testes locais** — 23 testes storage/FAT32 no host e em Miri;
  fmt, Clippy do workspace e kernel com todas as features,
  actionlint e diff. Passaram GPT principal e de reserva nos quatro
  cenários BIOS/UEFI debug/release em QEMU 10.0.13; GPT de reserva
  também em BIOS release no QEMU 8.2.2. Uma GPT inválida foi recusada
  em BIOS e UEFI release: o autoteste falha deliberadamente depois
  da limpeza e o runner espera esse pânico. Repetiram-se a fila
  sintética de doze sectores e os ensaios initrd com GPT principal
  em BIOS release e GPT de reserva em UEFI release.
- **Proteções** — sem unsafe ou dependências novas. Pedidos de sectores
  inteiros e limites verificados antes de I/O; fila serializada sem
  reentrância; o erro do parser conserva a sequência de reset,
  desativação de bus mastering e libertação de DMA.
- **Pendente** — CI do novo head do #112. O mount permanente no VFS
  e a exposição a processos normais ainda não estão implementados.
  Estes ensaios são locais em QEMU, não validação de hardware real.


### [2026-11-30] — CODEX (interface comum para os backends VFS)

- **Integração** — os quatro workflows de main `b95a5e1` (#146)
  passaram. O #112 foi integrado em `99bf73f` após 21 checks verdes
  em `2c08a8a`; CI dessa main ainda em curso.
- **Feito** — `FileSystem`, `ReadOnlyFile` e `EntryInfo` permitem usar
  initrd e FAT32 através das mesmas operações, com vistas emprestadas,
  comprimento de 64 bits e erros comuns. Conservam diagnósticos de
  integridade e terminam a iteração após erro de leitura. As APIs
  inerentes anteriores permanecem disponíveis. O ensaio GPT/FAT32
  usa agora esta interface para listar a raiz e validar ficheiro,
  comprimento, conteúdo e EOF. Implementação inicial em `cc2e2e1`.
- **Testes locais** — 13 testes VFS no host e em Miri, incluindo
  falhas de I/O e cadeias/entradas inválidas; fmt, Clippy do workspace
  e do kernel com todas as features, actionlint e diff. O novo
  marcador passou com GPT principal e de reserva em BIOS/UEFI
  debug/release no QEMU 10.0.13 e GPT de reserva em BIOS release
  no QEMU 8.2.2. Passaram ainda a imagem initrd com GPT de reserva
  em UEFI release e a shell release com Pantufa e quatro CPUs.
- **Proteções** — sem unsafe novo. Uma dependência interna de
  kitty-vfs para kitty-fat32; nenhuma dependência externa nova.
  O contrato exige dados estáveis e verificação de capacidades pelo
  kernel. Leituras que falhem podem ter escrito parte do destino.
- **Pendente** — CI e integração do novo PR. Mount permanente do
  disco e acesso através dos handles de processos continuam por
  implementar. Hardware real ainda não validado.

- **Correção da CI deste PR** — faltava a dependência interna FAT32 no
  lockfile separado de `fuzz/`. Lockfile sincronizado; `cargo fetch`
  com `--locked --offline` passou. Fuzzing defensivo de initrd e FAT32
  com AddressSanitizer passou durante 15 segundos por alvo (43 725 e
  287 537 execuções, respetivamente). A primeira CI teve ainda um
  timeout no ensaio IRQ0/PIT em BIOS release; diagnóstico em curso.


### [2026-11-30] — CODEX (posse da concessão DMA pela fila)

- **Integração** — os quatro workflows de main `99bf73f` (#112)
  passaram. O #147 está em validação no head `82de7ea`, que corrige
  o lockfile de fuzzing. O timeout IRQ0/PIT da primeira CI não foi
  reproduzido em três ensaios locais BIOS release com QEMU 8.2.2.
- **Feito** — `OwnedVirtioBlockQueue` conserva a concessão DMA por
  valor, preparando uma fila que pode permanecer num controlador.
  `from_dma` devolve a concessão se a inicialização falhar;
  `into_dma` recupera-a para o teardown. O alias emprestado
  `VirtioBlockQueue` mantém o construtor anterior. `&mut M` delega
  o trait `DmaMemory` na mesma concessão. O autoteste passa a usar
  a fila com posse e devolve a memória apenas após reset confirmado
  e bus mastering desligado. Implementação em `81a6a8f`.
- **Testes locais** — 33 testes PCI no host e em Miri; fmt, Clippy
  do workspace e kernel com todas as features, actionlint e diff.
  Doze sectores sintéticos passaram em BIOS/UEFI debug/release no
  QEMU 10.0.13 e BIOS release no QEMU 8.2.2. GPT principal e de
  reserva passaram em BIOS e UEFI release. Capacidade zero foi
  recusada em BIOS e UEFI release, devolvendo a concessão e
  concluindo teardown antes da falha deliberada do autoteste.
  Uma GPT inválida também seguiu esse caminho. Após juntar o #147,
  repetiram-se Clippy, GPT de reserva com a interface VFS em BIOS
  release e recusa de capacidade zero em UEFI release.
- **Proteções** — sem unsafe ou dependências novas. Recuperar a
  concessão não pára o dispositivo; só pode ser libertada/reutilizada
  depois de reset e desativação de bus mastering. Os limites e o
  estado de falha da fila são os mesmos nos modos com posse e
  emprestado.
- **Pendente** — CI e integração do novo PR, depois do #147. O
  controlador permanente, o mount e os handles de processos são
  os passos seguintes. Sem validação em hardware real.
### [2026-11-30] — CODEX (diagnóstico do bloqueio com Pantufa)

- **Estado** — #147 integrado em `4b68e9e` depois de 21 checks
  verdes no head `82de7ea`. Os workflows de segurança, memória e
  parsers de main passaram, mas a matriz BIOS release teve timeout
  no arranque com Pantufa. O #148 (`a10124e`) está aberto e tem a
  mesma falha; permanece por integrar.
- **Correção do diagnóstico anterior** — os registos atribuíram
  inicialmente o timeout ao IRQ0/PIT. A ordem do runner e a
  compilação do crate Pantufa identificam o cenário `pantufa`,
  imediatamente depois de `double-fault`. A última mensagem é a
  validação das entradas de user mode, antes dos testes de processos.
  Os três ensaios PIT locais passaram, mas não reproduzem este caso.
- **Validação** — cinco arranques Pantufa BIOS release com os mesmos
  pacotes QEMU 8.2.2/SeaBIOS da CI passaram localmente. O ensaio com
  marcadores da primeira frame e do warmup de processos também passou.
  Clippy do workspace e fmt passaram. Ainda não há correção confirmada.
- **Progresso guardado** — o controlador virtio persistente está no
  commit local `b363d9c`, ramo `codex/virtio-controlador`, worktree
  `/dev/shm/kitty-virtio-controlador`. A primeira leitura GPT de
  reserva após os testes de processos passou em UEFI release.
  Falta concluir a matriz, a documentação e criar o PR.
- **Próximo passo** — recolher o ponto de paragem com os marcadores
  na CI, corrigir o bloqueio de arranque e repetir a matriz afetada.
  Retomar a integração do #148 só depois de validação verde.


### [2026-11-30] — CODEX (cedência de CPU nas frames de arranque)

- **Causa e correção** — desenhar uma frame pode ultrapassar os 40 ms
  previstos. A espera passa então a zero; `sleep_ms(0)` retorna sem
  ceder. Como os guards de desenho impedem preempção, o renderer
  podia ocupar o CPU até uma interrupção cair fora desses guards,
  deixando o arranque preso antes do warmup de processos. Pantufa
  e o splash simples cedem agora explicitamente após cada frame,
  com os guards já largados.
- **Regressão** — `selftest-pantufa-overrun` força intervalo zero.
  Antes da correção, em `458bce3`, BIOS release no QEMU 8.2.2 com
  relógio por instruções ficou no warmup e terminou por timeout de
  60 s. Com a cedência, o mesmo ensaio completou o arranque e a
  animação. A CI conserva o cenário normal e acrescenta a regressão
  nos dois firmwares; em BIOS usa `-icount shift=3,align=off,sleep=off`.
- **Testes locais** — Pantufa normal e intervalo zero passaram em
  BIOS/UEFI debug/release no QEMU 10.0.13; intervalo zero em BIOS
  release no QEMU 8.2.2. Passaram a shell release com Pantufa e
  quatro CPUs em BIOS e UEFI, incluindo teclado e ficheiro initrd.
  A árvore final repetiu o ensaio com relógio por instruções.
  Passaram fmt, Clippy do workspace com todos os alvos, Clippy do
  kernel com todas as features, actionlint e diff.
- **Estado** — correção local concluída para atualizar o #149;
  CI do novo head e integração ainda pendentes. O #148 será
  atualizado com a correção antes de repetir os checks afetados.
- **Proteções** — sem unsafe ou dependências novas. Marcadores
  provisórios de diagnóstico removidos. O contrato do worker em
  INTERFACES.md exige cedência também quando não resta tempo de espera.


### [2026-11-30] — CODEX (controlador virtio entre chamadas)

- **Integração** — #149 integrado em `69da43a` após 21 checks verdes
  em `c316314`. #148 integrado em `d2146d8` após os checks verdes no
  head `14bbadd`, já com a correção de Pantufa. A CI de main ainda
  está a decorrer; não confundir esses resultados com os do PR.
- **Feito** — a feature opt-in `virtio-block` conserva função PCI,
  BAR e fila DMA entre chamadas. `Disk` implementa `ReadSectors`
  com identidade e geometria estáveis; serializa um sector por guard.
  `shutdown` remove o controlador, confirma reset e bus mastering
  desligado e liberta DMA. Tokens antigos deixam de permitir I/O.
  O modo normal sem a feature mantém o comportamento anterior.
- **Testes locais** — GPT principal e de reserva em BIOS/UEFI
  debug/release no QEMU 10.0.13, com quatro CPUs e dois leitores de
  sectores. GPT/FAT32 é verificado duas vezes na thread de arranque
  depois dos testes de processos/SMP; limites e tokens revogados
  também são verificados. Passou BIOS release no QEMU 8.2.2.
  Passaram ainda GPT inválida com teardown antes do pânico esperado,
  controlador retido no caminho normal, capacidade zero recusada,
  ausência de dispositivo e recusa do transporte apenas legado.
  Passaram fmt, Clippy do workspace com todos os alvos e do kernel
  com todas as features, actionlint e diff.
- **Stack** — montar GPT/FAT32 nas pequenas threads de transporte
  excedeu a stack em debug. Os workers verificam agora sectores com
  buffers de 512 bytes; a montagem fica na thread de arranque.
  Antes de ligar a montagem a processos, validar o orçamento de
  stack desse caminho e evitar remontar a tabela GPT em cada leitura.
- **Proteções** — sem unsafe ou dependências externas novas. Polling
  limitado, pedidos limitados à capacidade, nenhuma escrita de dados.
  Em falha de paragem, o alocador não reutiliza a concessão DMA.
- **Pendente** — CI e integração do novo PR. Mount permanente no VFS
  e handles de processos ainda por implementar. Hardware real não
  foi testado. Implementação inicial guardada em `b363d9c`.


### [2026-11-30] — CODEX (vista de partição com posse do leitor)

- **Feito** — `Gpt::into_partition` transfere o leitor para uma vista
  limitada que sobrevive à tabela GPT. Um número inexistente devolve
  a tabela intacta para nova escolha. A API emprestada mantém-se.
  O ensaio GPT/FAT32 do núcleo monta agora esta vista com posse.
  Implementação em `88743b3`, seguida da integração de main.
- **Testes locais** — 25 testes host e os mesmos 25 em Miri para
  storage/FAT32; leitores não Clone, sectores de 512/4096 bytes,
  GPT de reserva, nova escolha após erro e limites sem alterar o destino.
  Fuzzing GPT: 315822 execuções em 16 s, sem falhas.
  QEMU 10.0.13 BIOS/UEFI release com GPT principal e de reserva;
  controlador persistente em UEFI release com quatro CPUs, GPT de
  reserva e dois leitores. Passaram fmt (incluindo fuzz), Clippy do
  workspace com todos os alvos e do kernel com todas as features,
  fetch do lockfile fuzz offline, actionlint e diff.
- **Integração** — #149 (`69da43a`) e #148 (`d2146d8`) têm os quatro
  workflows de main verdes. #150 integrado em `d40b576` após 21
  checks verdes no head `4af3d40`; CI de main ainda em curso.
- **Proteções** — sem unsafe, dependências novas ou alterações de
  permissões. A estabilidade do leitor continua a ser exigida.
- **Pendente** — CI e integração desta vista; montagem permanente
  e handles de processos continuam por implementar. Próximo passo:
  conservar a montagem FAT32 e validar o orçamento de stack antes
  de abrir o caminho de processos. Hardware real não foi testado.


### [2026-11-30] — CODEX (ficheiros FAT32 com montagem partilhada)

- **Feito** — `open_shared` conserva a montagem FAT32 através de Arc;
  o ficheiro oferece leituras por offset com cursores independentes.
  Partilha a validação de `open` e implementa `ReadOnlyFile`, sem
  pesquisar novamente diretórios ou GPT. Implementação `f723f19`.
- **Testes locais** — 27 testes host e os mesmos 27 em Miri para
  FAT32/VFS, incluindo leituras concorrentes, montagem conservada
  após largar a referência original, vazio, cadeia inválida e erro
  de leitura. Fuzz FAT32: 311474 execuções em 16 s sem falhas.
  QEMU 10.0.13 BIOS/UEFI release com GPT principal e de reserva,
  controlador persistente, quatro CPUs e dois leitores; BIOS/UEFI
  debug com GPT de reserva. O teste larga a montagem original e lê
  dados e EOF pelo ficheiro partilhado. A CI exige o novo marcador.
  Passaram fmt (incluindo fuzz), Clippy do workspace/all-targets e
  do kernel/all-features, actionlint e diff.
- **Proteções** — sem unsafe ou dependências novas. Dados e geometria
  continuam estáveis; falhas de leitura não podem ser tratadas como
  EOF. Cada chamada volta a percorrer a cadeia até ao offset pedido;
  a API emprestada mantém o cursor sequencial anterior.
- **Pendente** — depende da vista com posse do leitor (#151), ainda
  em CI. Publicar este PR e verificar a CI. Montagem permanente no
  VFS de processos e handles ainda por ligar. Sem hardware real.


### [2026-11-30] — CODEX (montagem FAT32 nos processos)

- **Feito** — feature opcional `disk-fs`: monta a partição GPT 1 uma
  vez na stack de arranque e conserva o FAT32 em `/disk`, só de leitura.
  Recusa colisões com o initrd e mantém os mesmos slots de handles do
  init. Os DIR/FILE retêm a montagem; direitos, limites de caminhos e
  gerações continuam verificados. Implementação em `063d5ad`.
- **Erros** — `file_read` só copia para user space após sucesso.
  `E_IO` (-13) distingue falhas de armazenamento/corrupção de EOF.
  `process_spawn` só passa ao loader uma imagem completamente lida;
  distingue I/O, tamanho e memória, mantendo o validador ELF.
- **Testes locais** — 267 testes do workspace; Clippy workspace com
  todos os alvos e kernel com todas as features, fmt, actionlint e diff.
  QEMU 10.0.13: GPT principal/reserva × BIOS/UEFI × debug/release,
  quatro CPUs e dois processos Ring 3 em cada caso. Verificados dados
  fragmentados, EOF, fecho/duplicação, direitos, caminhos e ELF inválido.
  Após parar o dispositivo, leitura e execução pelo handle devolvem
  E_IO sem copiar dados. Passou também BIOS release no QEMU 8.2.2 da CI.
  No caminho normal, colisão `/disk`, GPT inválida e dispositivo ausente
  foram recusados e o arranque completou com o initrd.
- **CI** — novos cenários Ring 3 em debug/release nos dois firmwares,
  reserva em release, GPT inválida e ausência de dispositivo. Falta
  correr a CI deste PR. #151 integrado em `969bc94`; #152 integrado
  em `2774a36` após CI verde. Os workflows de main ainda estão em curso.
- **Proteções** — sem unsafe ou dependências novas; montagem opcional,
  nenhum pedido de escrita e sem substituição de mounts/dispositivos.
  Orçamento de stack validado pelo caminho normal das syscalls (32 KiB),
  sem remontar GPT nos processos. Hardware real não foi testado.
- **Próximo passo** — verificar CI e integrar; acrescentar uma opção
  normal de disco ao xtask e um ensaio da shell a ler `/disk`.


### [2026-11-30] — CODEX (disco só de leitura no xtask e na shell)

- **Feito** — `--disk <imagem-raw>` em run/test/test-shell. Valida
  ficheiro regular, não vazio e com sectores de 512 bytes completos;
  liga virtio moderno com formato raw explícito e read-only nos dois
  nós QEMU. Argumentos JSON conservam caracteres especiais do nome.
  BIOS dá prioridade ao CD sobre o MBR protetor do disco de dados.
  Implementação `0fea074`; guia Ubuntu e comando da shell documentados.
- **Testes locais** — 19 testes xtask; Clippy workspace/all-targets,
  fmt, actionlint e diff. Shell real com teclado, Pantufa e quatro CPUs
  em BIOS/UEFI debug/release: initrd, prompt e todos os bytes de
  `disk/KITTY.TXT`. Nome da imagem com espaços, vírgula e aspas; SHA256
  do conteúdo igual antes/depois dos quatro ensaios. `xtask test --disk`
  com handles Ring 3 passou em BIOS release no QEMU 8.2.2. Argumentos
  inválidos, caminho ausente, diretório, imagem vazia, sector incompleto,
  opção repetida e uso em `iso` recusados antes de compilar/arrancar.
- **CI** — em release, a shell com disco passa a ser ensaiada nos dois
  firmwares. #153 continua aberto: a primeira CI debug revelou setup
  de imagem/wrapper restrito a release; corrigido em `6558790` com
  preparação comum, validada pelo bloco real do runner. CI desse head
  ainda em curso, sem integrar enquanto não estiver verde.
  #150, #151 e #152 já têm os quatro workflows de main verdes.
- **Proteções** — sem unsafe ou dependências novas. Sem escrita,
  deteção automática de formato ou interpretação do nome pela shell.
- **Próximo passo** — integrar #153 e este PR após CI verde, confirmar
  main e continuar a Fase 9. Hardware real permanece por validar.


### [2026-11-30] — CODEX (ATA IDENTIFY e FIS de leitura AHCI)

- **Feito** — crate local `kitty-ahci`, no_std, sem dependências e sem
  unsafe: valida a resposta IDENTIFY DEVICE, capacidade LBA48, DMA/LBA,
  sectores de 512/1024/2048/4096 bytes e checksum opcional. Só codifica
  READ DMA EXT com intervalo e contagem explícitos. D-073 e interfaces
  documentam os limites. Implementação `620018a`, depois main `9088667`.
- **Testes locais** — cinco testes host e cinco em Miri: comprimentos,
  dispositivos packet, bits de validade, geometrias/capacidades inválidas,
  checksum, os seis bytes LBA, contagens e limites sem overflow.
  Fuzz ATA: 2449043 execuções em 21 s sem falhas. Build bare metal do
  crate, fmt (incluindo fuzz), Clippy workspace/all-targets e kernel/
  all-features, lockfile fuzz offline, actionlint e diff passaram.
- **QEMU** — resposta IDENTIFY recebida por DMA e verificada depois de
  parar os motores, desligar bus mastering e libertar a concessão.
  BIOS/UEFI debug/release no QEMU 10.0.13; BIOS release no QEMU 8.2.2,
  com a imagem ATA de 4096 sectores. ATAPI recusado depois do cleanup
  no ensaio negativo BIOS release. Após integrar main, repetiram-se
  Clippy e os quatro arranques. CI acrescenta os casos e o fuzz target.
- **Imagem de teste** — IDE emulado exige front end gravável; usa uma
  snapshot descartável sobre imagem sintética. O ensaio só envia IDENTIFY,
  sem escrever na imagem backing. Não foi usado hardware real.
- **Estado** — #153 integrado em `0ca2118` após 21 checks verdes no head
  `6558790`; os quatro workflows de main passaram. #154 integrado em
  `6befc8b` após 21 checks verdes no head `9201151`; main ainda em CI.
  Os 19 testes xtask host/Miri passaram com isolamento padrão.
- **Pendente** — CI e integração desta etapa. O comando de leitura é
  construído mas ainda não submetido: falta o transporte AHCI de sectores
  e a ligação ao VFS. Próximo passo: uma leitura DMA limitada por PRDT,
  com timeout, estado de falha e teardown confirmado.



### [2026-11-30] — CODEX (leituras AHCI por DMA)

- **Feito** — `ReadQueue<M>` conserva 8 KiB contíguos abaixo de 4 GiB,
  um slot e um PRDT. Valida motores/port, geometria, LBA e tamanho antes
  da submissão; polling limitado, PRDBC exato e fila inutilizada após
  falha. O destino só recebe dados após sucesso completo. Implementação
  `2cce545`, seguida da integração de main. Apenas dependência local HAL;
  sem unsafe ou dependências externas.
- **Testes locais** — dez testes host e dez em Miri: sectores 512/4096,
  concessões inválidas, motores antigos, registos recusados, reutilização,
  limites, timeout, erro de dispositivo/transferência, erro de acesso
  DMA sem publicação parcial e recusa de novos pedidos após falha.
  Fuzz ATA repetido: 1389182 execuções em 16 s sem falhas. Passaram build
  bare metal, fmt (incluindo fuzz), Clippy workspace/all-targets e kernel/
  all-features, fetch fuzz locked offline, actionlint e diff.
- **QEMU** — QEMU 10.0.13: leituras de doze sectores duas vezes e último
  sector em BIOS/UEFI debug/release, com quatro CPUs; percurso AHCI →
  sectores → GPT → FAT32/VFS nas cópias principal/reserva nos mesmos
  oito cenários. Ausência de disco e GPT inválida recusadas com cleanup.
  QEMU 8.2.2: leituras BIOS release e GPT de reserva BIOS/UEFI release.
  Confirma paragem, bus mastering off, concessão devolvida e função
  retirada sem reativação. A imagem fonte manteve o hash esperado.
- **Fixture UEFI** — OVMF reparava a GPT principal na snapshot de teste.
  A CI usa agora cópia descartável e blkdebug com `iotype=write`, para
  recusar escritas sem recusar leituras. Assim o marker confirma Backup
  também em UEFI. Tentativas anteriores com snapshot não contam como
  validação da GPT de reserva em UEFI.
- **Estado** — #155 integrado em `8f75779` após CI verde no head
  `f263b0a`. Segurança, memória e parsers de main passaram; BIOS debug
  da CI geral falhou no autoteste SMP antes dos handles de disco.
  O diagnóstico já mostrava `turn=2000`, `players_done=2`, nenhuma thread
  pronta nem TLB pendente. A corrida entre conclusão e verificação do
  prazo está a ser investigada separadamente. #153/#154 têm main verde.
- **Pendente** — CI deste PR, correção/validação do autoteste SMP e
  integração. Controlador AHCI permanente e handles AHCI ainda por ligar.
  A lógica de transporte é genérica; o teste do núcleo usa q35/port 1.
  Hardware real não foi testado.


### [2026-11-30] — CLAUDE (Fase 9d-3b: MSI-X)
- **Feito:**
  - `claim/msix.rs`: `enable_msix(entry, handler)`, `disable_msix_entry`, `disable_msix`, `msix_enabled` e `msix_entries`. O núcleo escolhe o vetor e compõe a mensagem. O MSI-X liga-se com todas as entradas mascaradas, e cada entrada só é desmascarada depois de a mensagem se ler de volta.
  - Os BAR com a tabela MSI-X ou o PBA nunca vão para o driver (`BarError::Interrupts`). O núcleo mapeia só as páginas da tabela (`map_range`, que o `map_bar` passou a usar).
  - O MSI e o MSI-X nunca estão ligados ao mesmo tempo. Largar a `PciFunction` desliga ambos.
  - Autoteste `selftest-pci-msix` (com `--disk`): uma leitura virtio-blk acaba numa MSI-X verdadeira. O teste monta uma fila mínima sua, porque a fila do driver suprime as interrupções no anel.
- **Testes locais (UEFI):**
  - `selftest-pci-msix` em debug e release, com 1 e 4 CPUs;
  - `selftest-pci-claim` (MSI), com 1 e 4 CPUs;
  - arranque normal com 1 e 4 CPUs, `selftest-xapic`;
  - `selftest-virtio-persistent` com o disco do `make_fixture.py`, o que confirma que o driver do Codex continua a mapear os seus BAR.
  - Experiência negativa feita à mão: com a entrada deixada mascarada, o teste falha. BIOS não testado localmente (falta `xorriso`).
- **Revisão de segurança:** 1 problema médio e 3 baixos, todos corrigidos (ver D-072): BAR sobrepostos na mesma função, BIR inválido, ordem das máscaras com o bus mastering, e bus mastering desligado quando a função fica marcada.
- **PRs abertos:** `claude/fase9d-msix` (este).
- **Proteções de segurança alteradas:** a tabela MSI-X é só do núcleo. O `map_bar` recusa os BAR dela.
- **À espera do Codex:**
  - Caso na matriz QEMU: `--features selftest-pci-msix --disk "$KITTY_TEST_DISK" --expect '[pci] MSI-X self-test passed'`, em BIOS e UEFI.
  - O virtio-blk pode deixar o polling:
    1. `enable_msix(0, handler)`;
    2. `queue_msix_vector = 0` da fila 0, lido de volta;
    3. a flag `VIRTQ_AVAIL_F_NO_INTERRUPT` a 0 no anel disponível.
    A ordem está em INTERFACES.md.
- **Avisos:**
  - Sem `unsafe` novo: o bloco `map_mmio` do `claim.rs` passou a mapear também um intervalo dentro do BAR (a tabela, para o núcleo). A linha está atualizada no UNSAFE.md.
  - Uma função com a tabela MSI-X no mesmo BAR dos registos (NVMe) ainda não se pode usar: esse BAR é recusado inteiro (D-072).

### [2026-11-30] — CODEX (integração e validação MSI-X)

- **Integração** — #156 integrado em `2a1faf1` após 21 checks verdes
  no head `bee4195`; os quatro workflows de main passaram. O #157 do
  Claude estava no head `146f999`, também
  com 21 checks verdes, mas ainda sem o ensaio MSI-X na matriz QEMU.
  O ramo `codex/msix-integracao-validacao` combina main e esse head,
  preservando ambos os HANDOFFs, sem push direto para o ramo do Claude.
- **Correção de revisão** — a capability MSI-X necessita de doze bytes.
  A leitura de `cap + 4/+8` podia transbordar num registo truncado no fim
  do espaço convencional. Os offsets são agora verificados antes de
  reservar a função ou escrever na configuração; devolve NotClaimable.
  O cálculo puro partilha o código usado pelo kernel e pelos testes.
- **Testes locais** — 21 testes xtask no host e 21 em Miri, incluindo
  os limites da capability e todos os offsets possíveis. Passaram fmt,
  Clippy workspace/all-targets e kernel/all-features. QEMU 8.2.2:
  MSI-X em BIOS/UEFI debug/release com 1 e 4 CPUs, oito arranques,
  leitura por DMA concluída na MSI-X, EOI e libertação dos vetores.
  A CI passa a executar o mesmo cenário em todos os perfis/firmwares.
- **Proteções** — sem unsafe ou dependências novas. BARs de tabela/PBA,
  máscaras, vetores e exclusão MSI/MSI-X revistos. Nenhuma reprodução
  ofensiva; apenas validação de limites e ensaios no QEMU autorizado.
- **Próximo passo** — integrar este complemento no #157 após CI verde,
  verificar o novo head desse PR e só depois integrar em main. Acompanhar
  a CI de main. Hardware real permanece por validar.

### [2026-11-30] — CLAUDE (Fase 12a: memória partilhada)
- **Feito:**
  - objeto MEMORY (`mm/shared.rs`, `proc/memory.rs`) e syscalls 15–18: `mem_create`, `mem_map`, `mem_unmap`, `mem_size`. Tipo 7 no `handle_info`;
  - o objeto é dono das páginas e os mapeamentos guardam um `Arc` (D-074). As páginas partilhadas nunca são executáveis. Um handle sem `WRITE` só dá mapeamentos só de leitura;
  - os endereços são escolhidos pelo kernel, a partir de um ponto aleatório por processo, com uma página de guarda;
  - limites: 16 MiB por objeto, 64 MiB no sistema, 64 mapeamentos por processo;
  - autoteste em cada arranque com dois processos em Ring 3 (marcador `[shm] self-test passed`).
- **Testes locais (UEFI):**
  - arranque normal em debug e release, com 1 e 4 CPUs;
  - `test-memory` e o scheduler com o temporizador do local APIC e 4 CPUs.
  - Experiências negativas feitas à mão: um mapeamento sempre de escrita e objetos não largados no `Drop` são ambos apanhados. BIOS não testado localmente (falta `xorriso`).
- **Revisão de segurança:** 0 problemas altos ou médios. Corrigidos: a reserva de páginas é verificada página a página, a contagem desce depois de as páginas serem devolvidas, e há guarda antes de um mapeamento. Fica para a Fase 15: um processo pode ocupar sozinho o limite de 64 MiB (falta quota por processo).
- **PRs abertos:** este (`claude/fase12a-memoria-partilhada`) e o #157 (MSI-X).
- **Proteções de segurança alteradas:** nova forma de dois processos partilharem memória, sempre controlada por direitos e nunca executável.
- **Próximo passo para o Codex:**
  - acrescentar as syscalls 15–18 ao `kitty-syscall`, com os tipos de erro (`docs/INTERFACES.md`);
  - fuzzing das syscalls de memória partilhada (Fase 12 do ROADMAP);
  - na ronda de red team da Fase 12: tentar mapear em escrita com um handle só de leitura, ou fazer sobreviver páginas depois de fechar tudo.
- **Avisos:** sem `unsafe` novo. A próxima tarefa minha é a 12b (canais de mensagens com transferência de handles).

### [2026-11-30] — CODEX (revisão e integração da memória partilhada)

- **Integração** — #157 integrado em main `b055cf9` após os 21 checks
  verdes no head `912a681`, incluindo o complemento #158. Os quatro
  workflows de main passaram nesse SHA.
  Este ramo combina #159 (`29bdd28`) e main por merge normal `2c3b1ae`,
  preservando os HANDOFFs, sem push direto para o ramo do Claude.
- **Revisão** — #160: a verificação da reserva por `stats` e a alocação
  eram operações PMM separadas. `alloc_frame_reserving` verifica a
  contagem e retira o frame sob o mesmo lock. O autoteste real do PMM
  verifica recusa na fronteira e com reserva máxima, sucesso até à
  fronteira, recusa seguinte e devolução da página. Sem unsafe novo.
- **Regressão visual** — na captura original BIOS/debug da CI do #159,
  os novos logs tinham feito scroll de `Hello from kitty-OS`. O teste
  visual passa a usar uma feature só de teste que pára após desenhar a
  saudação e publica um marcador apenas na série. A referência não muda.
  O cenário de arranque completo continua separado e exige `[shm]`.
- **Testes locais** — QEMU 8.2.2: quatro capturas BIOS/UEFI debug/release
  iguais à referência; oito arranques completos nesses perfis/firmwares,
  com 1/4 CPUs, incluindo direitos, page fault do leitor e libertação de
  todas as páginas. `test-memory` passou em BIOS e UEFI/release.
  Passaram 21 testes host e 21 em Miri, fmt incluindo fuzz, Clippy
  workspace/all-targets e kernel/all-features, actionlint e diff.
- **Próximo passo** — CI deste complemento, merge no #159, CI no novo
  head e merge em main autorizado pelo utilizador. Voltar a verificar
  main; biblioteca de syscalls, fuzzing dos novos argumentos e quotas
  por processo continuam nas etapas seguintes. Hardware real não testado.

### [2026-11-30] — CODEX (frames repetidas do Pantufa)

- **Feito** — o renderer reutiliza a apresentação enquanto o relógio,
  o progresso e a prontidão forem iguais à última frame. Continua a
  ceder CPU mesmo quando a frame é repetida.
- **Validação local** — QEMU UEFI release passou o ensaio de intervalo
  zero, com o arranque concluído antes da animação. Passou também a
  entrega à shell em Ring 3 com quatro CPUs.
- **Integração** — complemento à issue #90. Sem dependências, memória
  de imagem adicional ou código `unsafe`. A ligação ao login gráfico
  acompanha a implementação dessa interface.
### [2026-11-30] — CODEX (prazo do autoteste SMP)

- **Feito** — antes de declarar timeout, o autoteste volta a ler a
  condição. Uma thread pode concluir entre a leitura da condição e
  a verificação do prazo.
- **Diagnóstico** — em BIOS debug, a CI encontrou o timeout após os
  dois participantes concluírem os hand-offs no #170. O caso de leitura
  AHCI do #174 mostrou o mesmo padrão para as oito threads ocupadas.
  Uma segunda falha no #174 mostrou poucos ticks entregues pelo QEMU
  apesar de o TSC já ter ultrapassado o prazo. Com temporizador, a
  espera acompanha o relógio do sistema e permite que a IRQ acorde
  a thread de teste. Há um limite separado em ciclos TSC.
- **Validação local** — QEMU BIOS debug passou com quatro CPUs, com
  um AP recusado, sem temporizador e no cenário AHCI com quatro CPUs.
  Fmt e Clippy do kernel com todas as features passaram.
- **Integração** — correção independente para main. Mantém as asserções
  de SMP e o scheduler usado em produção.

### [2026-11-30] — CLAUDE (Fase 13: especificação do protocolo de janelas)
- **Feito:**
  - o protocolo compositor ↔ aplicações em `docs/INTERFACES.md` ("Protocolo de janelas"), com o porquê das escolhas na D-077. Cobre:
    - a ligação só através do `init`, com o nome confiável da aplicação (`NEW_CLIENT`);
    - o formato das mensagens: cabeçalho `op/len/serial`, tamanho exato, número de handles fixo, e qualquer violação desliga o cliente;
    - os pedidos (`HELLO`, `CREATE_WINDOW`, `ATTACH_BUFFER`, `COMMIT`, `SET_TITLE`, `DESTROY_WINDOW`) e os eventos (`WELCOME`, `WINDOW`, `RELEASE`, `FRAME_DONE`, `FOCUS`, `KEY`, `POINTER`, `POINTER_LEAVE`, `CLOSE_REQUEST`, `ERROR`);
    - os buffers MEMORY: o compositor recebe-os sem `WRITE` e sem `TRANSFER`, e o tamanho vem do `mem_size`;
    - os limites;
    - as regras de foco, rato, Ctrl+Alt+Del e barra confiável;
    - o compositor que nunca bloqueia num cliente;
  - SECURITY.md (isolamento entre janelas → DESENHO) e ROADMAP.
- **Revisão de segurança do desenho:** 3 problemas altos, 6 médios e 6 baixos, todos incorporados (D-077):
  - limites que não cabiam nos mapeamentos do compositor;
  - `NEW_CLIENT` falso vindo de uma aplicação;
  - identificadores de janela sem dono;
  - roubo de foco e cliques à traição;
  - caracteres Unicode de formatação nos títulos;
  - política da fila de eventos.
- **PRs abertos:** este (`claude/fase13-protocolo`; cita a 12b, por isso fundir depois do #162), mais #162, #163 e #165.
- **Proteções de segurança alteradas:** nenhuma ainda (só especificação).
- **Para o Codex:**
  - implementar o protocolo, de preferência num crate partilhado de codificação e descodificação (`kitty-wm-proto`, por exemplo) usado pelo compositor e pela biblioteca do cliente, com fuzzing do descodificador;
  - ligar a pilha de janelas, o damage e o cursor (D-125, D-127, D-139) às regras de foco e de input da especificação;
  - até haver espera em vários objetos, o protótipo pode ler sem bloquear e ceder com `yield`.
- **Próximo passo meu:** no kernel, esperar em vários objetos (input + canais) e `clock_now`; depois a revisão de segurança do compositor.

### [2026-11-30] — CLAUDE (Red team, ronda 2: ataque à área do Codex)
- **Feito:**
  - ataque às Fases 10–12 do Codex, com dois modelos de atacante: um processo sem privilégios com acesso a `/disk`, e um disco hostil;
  - analisados FAT32, GPT, leitor de sectores, `proc/fs.rs` (disco) e a fila virtio-blk;
  - **1 falha baixa**, #164: leitura O(N²) dos ficheiros de `/disk`. A PoC é um teste no host em `tests/security/redteam/2-fat32-leitura-quadratica/`: 2 098 176 leituras para 2048 clusters;
  - `docs/REDTEAM.md`: a secção da ronda 2 e o placar.
- **PRs abertos:** este (`claude/redteam-ronda2`), mais #162 (12b) e #163 (12c).
- **Proteções de segurança alteradas:** nenhuma (só PoC e documentação).
- **Para o Codex:**
  - corrigir a #164 e registar a PoC no runner e no manifesto (`run.py`, `manifest.json`): primeiro `aberta`, depois `corrigida`;
  - a vossa ronda 2 contra a minha área: DISPLAY, INPUT, MEMORY (12a), CHANNEL (12b) e MSI/MSI-X (9d-3).
- **Avisos:** a PoC é um crate próprio (com `[workspace]`), fora do workspace principal. Corre com `cargo test --release --manifest-path …`.

### [2026-11-30] — CLAUDE (Fase 12b: canais de mensagens)
- **Feito:**
  - objeto CHANNEL (`proc/channel.rs`) e syscalls 19–21: `channel_create`, `channel_send`, `channel_recv`. Tipo 8 no `handle_info`; erro novo `-14 E_CLOSED`;
  - transferência de handles segundo a D-058: `TRANSFER`, o handle sai do emissor, os direitos só diminuem, tudo ou nada;
  - limites: 512 B, 8 handles, 16 mensagens por sentido, 256 canais;
  - a libertação de cadeias de canais é feita sem recursão (D-075);
  - autoteste em cada arranque (marcador `[ipc] self-test passed`).
- **Testes locais (UEFI):** debug e release, com 1 e 4 CPUs, `test-memory`, o scheduler com o temporizador do local APIC, `selftest-xapic`, `selftest-preempt` e `selftest-sched-priority`. Experiências negativas apanhadas: direitos a mais, kill sem acordar, sem a regra contra ciclos, e o cemitério antigo (o kernel pendurava). BIOS não testado localmente.
- **Revisão de segurança:** 1 problema alto, 1 médio e 2 baixos, todos corrigidos (D-075):
  - **alto:** um deadlock no cemitério com uma cadeia de canais;
  - **médio:** ciclos que prendiam objetos para sempre, agora impossíveis;
  - **baixos:** objetos largados com a tabela de handles presa, e o `wake_all` global.
  - Ativei `significant_drop_in_scrutinee` e marquei os guardas dos locks. O lint encontrou ainda o `WaitQueue::wake_all`, que segurava o lock da fila durante cada `wake`; também ficou corrigido.
  - **2.ª revisão:** os 4 problemas confirmados como corrigidos. Encontrou mais 1 médio (um underflow na contagem `carrying`, que dava pânico em debug), já corrigido com contas exatas e saturadas, e 2 baixos de documentação (a ordem dos locks e tirar `TRANSFER` às cópias de pontas).
- **PRs abertos:** este (`claude/fase12b-canais`).
- **Proteções de segurança alteradas:** os handles passam a poder mudar de processo depois do arranque, sempre com `TRANSFER` e só para menos direitos.
- **Próximo passo para o Codex:**
  - syscalls 19–21 e `E_CLOSED` no `kitty-syscall`;
  - fuzzing dos canais;
  - na ronda de red team da Fase 12: tentar escalar direitos, prender handles numa fila cheia, ou fazer ciclos de canais.
- **Avisos:**
  - sem `unsafe` novo;
  - sem ciclos: uma ponta que está dentro de uma mensagem não recebe pontas até ser entregue (`E_BUSY`); está em INTERFACES.md;
  - **armadilha local:** depois de uma experiência negativa, repor o ficheiro com `Move-Item` mantém a data antiga e o cargo reutiliza o binário estragado. É preciso fazer `touch` ao ficheiro.

### [2026-11-30] — CLAUDE (Fase 12c: latência do IPC)
- **Feito:**
  - medição em cada arranque, em Ring 3 com `rdtsc` (marcador `[ipc] latency`, D-076):
    - `send` + `recv` num processo;
    - ida e volta entre dois processos (um ping-pong com `recv` bloqueante).
  - **Base no QEMU TCG** (release): ~35 000 e ~580 000 ciclos, contra ~7 000 de uma syscall nula. Não se otimiza nada sem medições em KVM ou hardware.
  - **Corrigido também:** o autoteste dos canais esperava com 2000 cedências fixas. Com o Pantufa ativo, cada cedência pode custar uma frame, e o `test-shell --pantufa` dava timeout. Agora espera pela condição real. O commit está no #162.
- **Testes locais (UEFI):** debug e release, com 1 e 4 CPUs.
- **PRs abertos:** #162 (12b) e este (`claude/fase12c-latencia`, assente no #162: fundir o #162 primeiro).
- **Proteções de segurança alteradas:** nenhuma.
- **Para o Codex:** se quiserem um `cargo xtask bench-ipc` (como o `bench-syscall`), o marcador `[ipc] latency` já está na série. A Fase 12 fica completa do meu lado; falta o fuzzing das syscalls 15–21.
- **Avisos:** os ciclos variam bastante no TCG; o teste nunca falha por números altos.

### [2026-11-30] — CLAUDE (Fase 13, kernel: relógio e espera em vários objetos)
- **Feito** (D-078):
  - `clock_now` (syscall 7), que devolve ns desde o arranque do temporizador, ou `E_NOENT` se não houver temporizador;
  - `object_wait(handles, n, timeout_ms)` (syscall 22), que espera em até 16 CHANNEL/INPUT, devolve uma máscara e aceita timeout. Assenta no `sched::wait::wait_any`, numa fila acordada em cada tick e numa fila de `kill` por processo;
  - 128 mapeamentos de MEMORY por processo;
  - autoteste em cada arranque, com o marcador `[wait] self-test passed`.
- **Testes locais (UEFI):**
  - debug e release, com 1 e 4 CPUs;
  - temporizador do local APIC, `test-memory`, `selftest-preempt` e `selftest-xapic`;
  - `test-shell --pantufa`, com 1 e 4 CPUs.
  - Experiência negativa: o kill sem acordar é apanhado.
- **PRs abertos:** este (`claude/fase13-kernel`, assente no #163, que assenta no #162), mais #165 e #166.
- **Revisão de segurança:** sem problemas altos. Corrigidos:
  - o tick só acorda quando passa o prazo mais próximo, com um limite de trabalho na interrupção;
  - um objeto só pode ser mapeado uma vez em cada processo (`E_BUSY`), o que limita as tabelas de páginas;
  - o prazo é arredondado para cima;
  - `n = 0` sem limite dá `E_INVAL`.
- **Proteções de segurança alteradas:** cada MEMORY só pode ser mapeado uma vez em cada processo. Os processos passam a poder dormir com prazo e em vários objetos, sempre com `READ` em cada um.
- **Para o Codex:**
  - as syscalls 7 e 22 no `kitty-syscall`;
  - o compositor pode dormir com `object_wait([INPUT, clientes…], n, prazo_da_frame)`.
- **Avisos:**
  - a fila do temporizador acorda toda a gente com prazo em cada tick. É barato com poucos processos à espera; só se muda com uma medição;
  - o #166 também acrescenta uma linha "Kernel para o compositor" (TODO) ao ROADMAP. Ao fundir os dois, fica a versão FEITO deste PR.

### [2026-11-30] — CODEX (espera do autoteste de object_wait)

- **Feito** — a validação do processo com timeout depende de interrupções
  do temporizador. Enquanto espera, o autoteste cede o CPU e deixa o
  temporizador acordá-lo, com um orçamento TSC para distinguir um
  processo que não termina de um processo que sai com código errado.
- **Diagnóstico** — os logs das falhas debug no #167 mostram que o
  primeiro processo de `object_wait` não chegou ao código de saída
  esperado. O head original passou em QEMU 10.0.13 localmente, pelo que
  a confirmação da regressão no QEMU 8.2.2 fica para a CI.
- **Seguimento da CI** — o autoteste de `object_wait` passou. O cenário
  BIOS debug com uma CPU recusada declarou timeout no autoteste SMP e
  o relatório já mostrava os 2000 hand-offs e os dois participantes
  concluídos. A condição volta a ser lida na fronteira do prazo antes
  de devolver falha.
- **Integração** — complemento ao #167. Mantém as verificações de máscara,
  timeout, fecho e kill, sem alterar a syscall ou os seus resultados.

### [2026-11-30] — CODEX (capacidade de espera do compositor)

- **Feito** — `object_wait` aceita 32 handles. Assim, os 24 canais de
  clientes, o canal de controlo e o INPUT previstos na D-077 cabem numa
  única espera. O limite está documentado na ABI.
- **Validação local** — QEMU 10.0.13 em UEFI debug e BIOS release
  com quatro CPUs. O autoteste em Ring 3 valida o bit 31 e a recusa
  de um 33.º handle, além dos cenários anteriores. Fmt e Clippy do
  kernel com todas as features passaram.
- **Integração** — assenta na correção do autoteste do #170.
  Mantém as verificações de tipos e direitos e a espera continua
  com um limite fixo. Sem código `unsafe` adicional.

### [2026-11-30] — CODEX (mudança de leitor INPUT por canal)

- **Feito** — uma transferência de INPUT limpa a fila do leitor anterior
  antes de publicar a mensagem no canal, como no caminho de `process_spawn`.
  A limpeza ocorre após a validação e a remoção dos handles, fora dos locks
  da tabela e do espaço de endereços.
- **Validação local** — autotestes de INPUT e IPC em QEMU 10.0.13, UEFI
  debug e BIOS release com quatro CPUs. Fmt e Clippy do kernel com
  todas as features passaram.
- **Integração** — complemento ao #162. Sem alterações à ABI,
  às permissões de transferência ou a código `unsafe`.

### [2026-11-30] — CODEX (reservas nas filas IPC)

- **Feito** — `channel_send` reserva espaço na fila antes de mover
  handles. `channel_recv` reserva os slots na tabela antes de retirar
  a mensagem e usa buffers fixos para instalar ou fechar handles.
  Uma falha de reserva deixa a mensagem disponível para nova tentativa.
  Um fecho da ponta só devolve `E_CLOSED` ao emissor enquanto os handles
  ainda lhe pertencem. Se o fecho coincidir com um envio já aceite, a
  mensagem pode ser descartada e o resultado do envio é sucesso.
- **Validação local** — QEMU 10.0.13 em UEFI debug e BIOS release
  com quatro CPUs. Fmt, Clippy do kernel com todas as features e os
  autotestes de IPC passaram.
- **Integração** — assenta no #171, na cadeia do #162. A ordem dos
  locks continua tabela → canal. Não há drops de objetos enquanto a
  tabela está presa, novos blocos `unsafe` ou mudanças de ABI.

### [2026-11-30] — CLAUDE (Fase 15: quotas por grupo de processos)
- **Feito** (D-079):
  - `kernel/src/security/quota.rs`: grupos de quota com 16 MiB de MEMORY, 64 canais e 32 processos. O grupo de quem cria paga até o objeto morrer;
  - um pool partilhado pelas aplicações deixa sempre uma reserva aos grupos raiz (o `init`);
  - os filhos do `init` têm um grupo próprio, os outros filhos partilham o do pai;
  - `mem_create` e `channel_create` dão `E_NOMEM` acima da quota; `process_spawn` dá a falha de memória habitual;
  - autoteste `[quota]` em cada arranque.
- **Também nesta sessão:**
  - revi e fundi nos meus ramos o #170, #171, #173 e #175 do Codex;
  - fundi no `main` o #162, #163, #165, #166, #167 e #176, com a autorização do Rodrigo.
- **Testes locais (UEFI):**
  - debug com 1 e 4 CPUs, release com 4;
  - `test-shell` em debug e com `--pantufa --release`;
  - experiência negativa feita.
- **PRs abertos:** este (`claude/fase15-quotas`).
- **Proteções de segurança alteradas:** nova. Uma aplicação já não consegue esgotar sozinha a MEMORY nem os canais do sistema.
- **Para o Codex:**
  - o compositor e as aplicações devem tratar `E_NOMEM` no `mem_create`/`channel_create` como "quota cheia";
  - um cliente com 4 buffers de ecrã inteiro (1920×1080) não cabe em 16 MiB: dois cabem;
  - o `test-shell --pantufa` em debug leva ~80 s neste PC (limite de 60 s no `xtask`). Se falhar na CI, subir o prazo desse caso.
- **Avisos:**
  - um grupo é cobrado pelo que criou mesmo depois de entregar os objetos a outro processo. É de propósito: quem cria paga;
  - o gestor de sessão deve matar a árvore de processos de uma aplicação que sai. Os limites conhecidos estão na D-079;
  - a revisão de segurança encontrou 2 problemas médios e 3 baixos. Todos foram corrigidos ou documentados.

### [2026-11-30] — CLAUDE (Fase 15: registo de auditoria)
- **Feito** (D-080):
  - `kernel/src/audit`: anel de 256 registos de 40 bytes, sem endereços do kernel, com LOST e repetições agrupadas;
  - handle AUDIT (tipo 9) para o `init`;
  - `audit_read` (syscall 23);
  - eventos de `E_PERM` (no dispatcher, com limite de 32/s por grupo e SUPRIMIDOS), quota, spawn e falha;
  - autoteste `[audit]` em Ring 3.
  - Revisão de segurança: 1 problema médio, 4 baixos e 1 de documentação, todos corrigidos. O médio permitia esconder tentativas num registo já lido; um dos baixos permitia empurrar os registos dos outros para fora do anel.
- **Testes locais (UEFI):**
  - debug com 1 e 4 CPUs, release com 4;
  - `test-shell` em debug e com `--pantufa --release`;
  - experiência negativa feita.
- **PRs abertos:** este (`claude/fase15-auditoria`, assente no #181 das quotas, que é preciso fundir primeiro).
- **Proteções de segurança alteradas:** nova. As ações recusadas deixam rasto que só o administrador lê.
- **Para o Codex:**
  - a syscall 23 e o tipo 9 no `kitty-syscall`;
  - o `init` encontra o AUDIT pelo tipo (o número muda com o DISPLAY);
  - a aplicação que mostra o registo (Fase 15, vossa) lê com `audit_read` e mostra o LOST.
- **Avisos:** os eventos de ficheiros protegidos, rede e autenticação chegam com essas funcionalidades. Os pontos de chamada são `Process::audit` e `audit::record`.

### [2026-11-30] — CLAUDE (Fase 16: Poly1305 e ChaCha20-Poly1305)
- **Feito** (D-081):
  - `kitty-crypto::poly1305` e `kitty-crypto::aead` (RFC 8439), em tempo constante;
  - o `open` verifica antes de decifrar;
  - testes de resposta conhecida no arranque do kernel;
  - 15 testes no host (`cargo test -p kitty-crypto`), incluindo vetores de casos-limite gerados com uma referência de inteiros de precisão arbitrária.
- **Também:**
  - verifiquei e aprovei o #172 do Codex: a minha PoC da ronda 2 passa (ver o comentário no PR);
  - #181 (quotas) no `main`;
  - #182 (auditoria) verde, à espera de autorização para entrar no `main`.
- **Testes locais:**
  - host: `cargo test -p kitty-crypto`;
  - kernel: debug com 4 CPUs e release com 1, em UEFI;
  - experiência negativa feita.
- **PRs abertos:** este (`claude/fase16-poly1305`) e o #182.
- **Proteções de segurança alteradas:** nenhuma ativa ainda. Isto é a base para o disco encriptado e para a rede.
- **Para o Codex:** o adaptador `tests/crypto/host` descrito no `tests/crypto/README.md` pode usar `kitty_crypto::aead` para o vetor ChaCha20-Poly1305 (a crypto está no crate `kitty-crypto`, D-066).
- **Avisos:** faltam o Ed25519 (binários assinados) e o Argon2id.

### [2026-11-30] — CLAUDE (Fase 16: SHA-512)
- **Feito** (D-082):
  - `kitty-crypto::sha512` (FIPS 180-4), com as constantes calculadas a partir da definição;
  - 19 testes no host (vetores NIST, fronteiras do padding, divisões);
  - teste de resposta conhecida no arranque.
- **Testes locais:**
  - `cargo test -p kitty-crypto`;
  - arranque UEFI debug com 4 CPUs;
  - experiência negativa feita.
- **PRs abertos:** este (`claude/fase16-sha512`, assente no #183, Poly1305/AEAD).
- **Proteções de segurança alteradas:** nenhuma.
- **A seguir (meu):** Ed25519 (verificação) e binários assinados no ELF loader (`E_BADSIG`).

### [2026-11-30] — CLAUDE (Fase 16: verificação Ed25519)
- **Feito** (D-083):
  - `kitty-crypto::ed25519::verify`, estrita: S < L, A e R canónicos;
  - corpo GF(2²⁵⁵−19) em limbs de 51 bits;
  - 25 testes no host, com os vetores da RFC 8032 e vetores válidos e inválidos de uma referência própria;
  - teste de resposta conhecida no arranque.
- **Testes locais:**
  - `cargo test -p kitty-crypto`;
  - arranque UEFI debug com 4 CPUs;
  - experiência negativa feita (sem `S < L`, a assinatura maleável é aceite e os testes apanham-no).
- **Revisão de segurança:** 1 problema médio, corrigido. Uma chave pública de ordem pequena aceitava a mesma assinatura para qualquer mensagem (falsificação universal). Agora A e R de ordem pequena são recusados, e os 8 pontos de ordem pequena ficam nos testes. Foram também acrescentados testes para S = L, S = 2²⁵⁶−1, R com o sinal trocado e "−0".
- **PRs abertos:** este (`claude/fase16-ed25519`).
- **Proteções de segurança alteradas:** nenhuma ativa ainda.
- **A seguir (meu):** binários assinados. O ELF loader recusa programas sem assinatura válida (`E_BADSIG`), e o xtask assina no host com uma chave que nunca entra no repositório. É preciso decidir onde vai a assinatura no ficheiro e o modo de desenvolvimento.
- **Para o Codex:** o adaptador `tests/crypto/host` pode ligar o vetor Ed25519 ao `kitty_crypto::ed25519::verify`.

### [2026-11-30] — CLAUDE (Fase 16: programas assinados, parte 1)
- **Feito** (D-084):
  - formato do trailer (80 bytes no fim do ELF) e verificação no kernel (`kernel/src/proc/signed.rs`);
  - autoteste `[sign]` com uma imagem assinada no host por uma chave de teste descartável.
  - Decisões do Rodrigo: chave local por máquina (gerada pelo xtask, fora do git) e nenhum modo sem assinatura.
- **Ainda não aplicado:** o `init` e o `process_spawn` ainda aceitam programas sem assinatura. Isso entra no PR seguinte, com o assinador do host.
- **Testes locais:**
  - arranque UEFI debug com 4 CPUs;
  - experiência negativa feita (sem a verificação Ed25519, o autoteste falha).
- **PRs abertos:** este (`claude/fase16-assinatura`).
- **Proteções de segurança alteradas:** nenhuma ativa ainda.
- **Para o Codex:** o formato está no INTERFACES ("Programas assinados"). O PR seguinte vai assinar no fim do empacotamento do initrd, no xtask. Se preferirem fazer essa parte vocês, digam numa issue `para-claude`.
- **A seguir (meu):** a assinatura Ed25519 em tempo constante no host, a chave no xtask e ligar a recusa.

### [2026-12-01] — CLAUDE (Fase 16: programas assinados, parte 2)
- **Feito** (D-084):
  - assinatura Ed25519 em tempo constante no `kitty-crypto` (feature `sign`, só no host), com os vetores RFC 8032 TEST 1–3;
  - `xtask/src/signing.rs`: chave local por máquina em `build/signing/` (ou `KITTY_SIGNING_KEY`, um caminho), `cargo xtask sign <elf>...`, e o build do kernel recebe a chave pública;
  - o `shell-initrd`/`test-shell` e o `test-display` assinam o `/sbin/init` que empacotam (uma linha em cada);
  - kernel: `VerifiedImage` obrigatório no `spawn` e no `spawn_from_kernel`; `read_executable` lê primeiro o trailer; `process_spawn` devolve `E_BADSIG`; autoteste `exec_signatures` no marcador `[sign]`.
- **Testes locais:**
  - `cargo xtask test` e `test-shell` (UEFI debug) passam com o `init` assinado;
  - experiência negativa: um initrd com o `init` sem assinatura dá `[init] /sbin/init missing or invalid (/sbin/init is not signed with this build's key)`.
- **PRs abertos:** este (`claude/fase16-assinar-host`).
- **Proteções de segurança alteradas:** **ATIVA** a recusa de programas sem assinatura da chave da build (`init` e `process_spawn`).
- **Para o Codex:**
  - mexi no xtask (área vossa) só onde a D-084 previa: `signing.rs` novo, o comando `sign`, uma linha no `build_kernel` e uma linha em cada empacotamento;
  - **qualquer ELF novo no initrd tem de ser assinado** (`crate::signing::sign_file`), senão o kernel recusa-o com `E_BADSIG`. Detalhes no INTERFACES ("Programas assinados").
- **Avisos:**
  - um kernel construído sem `cargo xtask` não corre nenhum programa (por desenho);
  - a assinatura não protege contra quem controla a imagem de arranque (sem Secure Boot), e não está ligada ao nome do programa;
  - no Windows a chave é gerada pelo PowerShell, e o ficheiro fica só com acesso do utilizador (`icacls`).
- **A seguir (meu):** Argon2id (RFC 9106), para a chave do disco encriptado.

### [2026-11-30] — CODEX (leituras FAT32 com montagem partilhada)

- **Feito** — as leituras de um ficheiro partilhado usam posições
  registadas durante a validação da cadeia. Uma posição por cada 128
  clusters limita a procura inicial a 127 ligações FAT. Leituras
  sequenciais reutilizam a última posição publicada num par atómico.
- **Validação local** — 15 testes FAT32 e 13 VFS no host e em Miri.
  O teste de um ficheiro fragmentado conta acessos à FAT em leituras
  sequenciais e por offset. No QEMU UEFI debug com quatro CPUs,
  passaram os testes dos handles de disco em Ring 3, incluindo o EOF
  e a revogação. Fmt e Clippy do workspace passaram.
- **Integração** — correção da issue #164. Mantém o acesso concorrente
  sem lock sobre I/O, a validação integral na abertura e a montagem
  só de leitura. Sem `unsafe` ou dependências adicionais.

### [2026-12-01] — CODEX (Fase 9, descoberta AHCI)

- **Feito** — o autoteste descobre o controlador AHCI por classe PCI
  e lê as portas implementadas para localizar uma ligação SATA ATA.
  A descoberta de portas não escreve nos registos e salta ATAPI.
- **Validação** — testes host e Miri, Clippy, leitura GPT/FAT32 de
  um disco sintético na porta 3 de um segundo controlador e ensaio
  da ausência de disco.
- **Integração** — a posse permanente, a seleção do disco de produção
  e a entrega ao VFS continuam em aberto (#201).

### [2026-12-01] — CODEX (ELF assinados no initrd, #188)

- **Feito** — os empacotadores da shell e de DISPLAY usam um passo
  comum de staging. Só substituem o ELF de destino depois de o
  assinar com a chave D-084 da build.
- **Validação** — teste host de falha de assinatura, Clippy e arranque
  da shell com Pantufa e do exemplo DISPLAY em QEMU BIOS e UEFI.
- **Integração** — novos empacotadores usam `initrd::stage_executable`.
  O comando `cargo xtask sign` continua disponível para arquivos manuais.

### [2026-12-02] — CODEX (revisão dos ELF assinados no initrd, #203)

- **Feito** — o empacotamento volta a tentar a criação exclusiva quando
  encontra um temporário de uma execução interrompida. O nome inclui
  a extensão completa do destino para distinguir executáveis com o
  mesmo nome base.
- **Validação** — 26 testes do `xtask`, fmt, Clippy, shell em QEMU BIOS
  e DISPLAY em QEMU UEFI. O teste de regressão confirma que o destino
  sobrevive a uma falha de assinatura e que o temporário anterior fica
  intacto nas duas tentativas.

### [2026-12-01] — CODEX (regressões das Fases 6 a 9)

- **Feito** — #172 integrado e #164 encerrada. O runner passa a verificar
  o teste de regressão dos checkpoints FAT32 no host e os marcadores de
  isolamento Ring 3, direitos, ELF, spawn e ASLR em QEMU.
- **Integração** — a validação defensiva acrescenta cobertura ao runner.
  A ronda de revisão da área do núcleo continua em aberto.

### [2026-12-02] — CODEX (Fases 6–9, revisão defensiva)

- **Feito** — runner com BIOS e UEFI, quatro CPUs e confirmação de
  proteções de memória, isolamento de processos, RNG e invalidação
  do TLB. Um ensaio UEFI passa pela posse PCI, DMA e MSI.
- **Validação** — quatro checks do manifesto, fmt, Clippy e dois
  arranques com RDSEED e RDRAND desativados.
- **Pendências** — issue #216 para corrigir o esgotamento da geração
  de handles no núcleo e acrescentar a regressão específica.

### [2026-12-01] — CODEX (Fase 9, VFS sobre AHCI)

- **Feito** — o VFS monta a partir de uma capacidade de disco
  independente do transporte. Virtio conserva prioridade e o ensaio
  AHCI publica um controlador retido até à paragem.
- **Validação** — BIOS e UEFI release com quatro CPUs montaram GPT/FAT32
  em SATA, leram por handles em Ring 3 e verificaram revogação e
  libertação DMA. O ensaio virtio existente também passou em UEFI.
  Com QEMU 8.2.2 e OVMF com imagem de variáveis, o teste UEFI deixa
  o firmware enumerar o SATA secundário antes de arrancar pelo NVMe.
- **Integração** — o controlador AHCI é ativado pelo ensaio
  `selftest-ahci-disk-fs`. A seleção em hardware real e o controlador
  NVMe continuam pendentes.

### [2026-12-02] — CODEX (Fase 9, geometria NVMe)

- **Feito** — parser do Identify Namespace que valida a geometria,
  distingue formatos LBA legados e estendidos e recusa setores com
  metadados ou informação de proteção.
- **Validação** — cinco testes no host e em Miri, Clippy, fmt e
  compilação para `x86_64-unknown-none`.
- **Pendências** — acesso aos registos pela posse PCI (#194), filas de
  comandos e ensaios de leitura através do VFS.

### [2026-12-01] — CODEX (Fase 11, capacidades xHCI)

- **Feito** — leitura do cabeçalho xHCI através de `RegisterBlock`.
  Valida os três intervalos MMIO com base nas contagens anunciadas
  pelo controlador. O acesso é de leitura e limitado ao cabeçalho.
- **Validação** — testes host e Miri, Clippy do workspace e compilação
  para `x86_64-unknown-none`. A amostra de teste vem do BAR0 do
  controlador xHCI emulado pelo QEMU 10.0.13.
- **Próximo passo** — ligar a descoberta à posse PCI e inicializar
  as filas do controlador antes de enumerar dispositivos USB.

### [2026-12-01] — CODEX (Fase 11, ensaio PCI do xHCI)

- **Feito** — o autoteste descobre o controlador pela classe PCI,
  obtém a posse da função e lê as capacidades através do BAR0.
- **Validação** — em QEMU 8.2.2, BIOS e UEFI, o controlador NEC
  emulado expôs a geometria esperada com MSI-X desligado. Com MSI-X
  ligado, o núcleo recusou o BAR0. Ambos os casos verificam que o
  bus mastering está desativado.
- **Pendências** — inicialização e filas de transferência. O acesso
  ao BAR partilhado com a tabela MSI-X depende da interface em #194.

### [2026-12-01] — CODEX (Fase 11, paragem e reset do xHCI)

- **Feito** — paragem e reset com leitura limitada em cada etapa.
  Só o estado parado e pronto permite avançar para a configuração.
- **Validação** — 9 testes no host e em Miri. Em QEMU 8.2.2, BIOS e UEFI,
  o reset limpou a configuração de slots do controlador NEC emulado.
  O ensaio mantém a recusa do BAR partilhado com MSI-X e verifica o
  bus mastering desativado em ambos os casos.
- **Pendências** — transferência de controlo pelo firmware e filas DMA.

### [2026-12-01] — CODEX (Fase 11, posse do xHCI)

- **Feito** — validação da lista de capacidades estendidas e pedido
  de transferência pela capacidade USB Legacy Support. Após cedência,
  desativa os SMIs e confirma o estado por releitura.
- **Validação** — 17 testes no host e em Miri, incluindo firmware simulado
  que recusa a cedência e um controlador que mantém os SMIs ativos.
  Em QEMU 8.2.2, BIOS e UEFI, o NEC emulado confirma o percurso sem
  suporte legado até ao reset, com bus mastering desativado.
- **Pendências** — testar a transferência em hardware e preparar as
  filas DMA.

### [2026-12-01] — CODEX (Fase 11, filas xHCI)

- **Feito** — uma página DMA contém as filas de comandos e eventos,
  a tabela de segmentos e os apontadores para contextos. O autoteste
  confirma 48 conclusões No Op e liberta a página após paragem e reset.
- **Validação** — 20 testes no host e em Miri. Os ensaios BIOS/UEFI em
  QEMU 8.2.2 cobrem a reutilização das filas e a recusa do BAR com
  MSI-X. O endereço da tabela de eventos é publicado após ativação
  do bus mastering para permitir a leitura da tabela em estado parado.
- **Pendências** — enumeração USB, tratamento de eventos de porta,
  scratchpads e ensaios físicos.

### [2026-12-01] — CODEX (Fase 11, estado das portas xHCI)

- **Feito** — leitura do estado das portas anunciadas pelo controlador.
  Expõe a ligação, ativação e o identificador de velocidade disponível.
- **Validação** — 22 testes no host e em Miri. Em BIOS e UEFI, o QEMU
  8.2.2 reporta duas ligações entre cinco portas com teclado e rato USB
  emulados. Os 48 comandos No Op e a revogação do DMA continuam a passar.
- **Pendências** — capacidades de protocolo, reset de porta, enumeração
  e entrega de eventos HID ao sistema.

### [2026-12-01] — CODEX (Fase 11, protocolos das portas xHCI)

- **Feito** — associação de cada porta ao protocolo e ao tipo de slot
  anunciado pelo controlador. A leitura partilha a validação da lista
  de capacidades estendidas com a transferência de posse.
- **Validação** — 25 testes no host e em Miri. Em BIOS e UEFI, o QEMU
  8.2.2 distingue três portas USB 2 de duas USB 3 e confirma ambas as
  ligações em USB 2.
- **Pendências** — descodificação da velocidade, reset das portas,
  atribuição de slots e enumeração.

### [2026-12-01] — CODEX (Fase 11, slots xHCI)

- **Feito** — comandos Enable Slot e Disable Slot, com tipos anunciados
  pelo protocolo, validação do identificador devolvido e registo dos
  slots atribuídos. Um controlador sem slots livres pode continuar a
  aceitar outros comandos.
- **Validação** — 28 testes no host e em Miri. Em BIOS e UEFI, o QEMU
  8.2.2 atribuiu dois slots e reutilizou um depois de o libertar. O
  ensaio conserva os 48 comandos No Op e a revogação do DMA.
- **Pendências** — reset de portas, contextos de dispositivo e
  comando Address Device.

### [2026-12-01] — CODEX (Fase 11, reset das portas USB 2)

- **Feito** — reset após validação do protocolo e da ligação. A fila
  cruza a conclusão no registo com um evento da mesma porta e guarda
  as notificações de outras portas.
- **Validação** — 32 testes no host e em Miri. Em BIOS e UEFI, o QEMU
  8.2.2 confirmou dois resets com porta ativa e evento correspondente.
  Continuam a passar os comandos No Op, a gestão de slots, a devolução
  da página DMA e a proteção do BAR com MSI-X.
- **Pendências** — usar os tempos USB de estabilização e recuperação
  na enumeração, descodificar a velocidade e endereçar dispositivos.

### [2026-12-01] — CODEX (Fase 10, leitor TrueType)

- **Feito** — `kitty-gfx` lê as tabelas de fontes TrueType e resolve
  caracteres Unicode, incluindo fora do BMP. Verifica os offsets dos
  glifos, devolve as caixas de limites e preserva o contorno original.
- **Validação** — testes host e Miri, Clippy, alvo freestanding e
  fuzzing do leitor com AddressSanitizer.
- **Integração** — faltam a descodificação dos pontos e o desenho no
  framebuffer. O leitor não executa instruções de hinting.

### [2026-12-01] — CODEX (Fase 10, rasterização TrueType)

- **Feito** — contornos simples TrueType desenhados no Canvas BGRA
  com escala, linha de base, recorte, curvas quadráticas e vazios.
  Uma falha de formato ou de capacidade deixa a superfície intacta.
- **Validação** — testes host e Miri, Clippy do crate e alvo
  freestanding. O alvo de fuzzing passou a exercitar o desenho.
- **Integração** — assenta no #197. Faltam glifos compostos e
  as métricas horizontais para desenhar sequências de texto.

### [2026-12-01] — CODEX (Fase 10, glifos compostos)

- **Feito** — desenho de componentes TrueType com deslocamento e
  transformação, mais avanço e margem esquerda das métricas horizontais.
  O rasterizador limita a expansão dos componentes.
- **Validação** — testes host e Miri, Clippy, alvo freestanding e
  AddressSanitizer. Open Sans e osifont desenharam texto com cedilha,
  til, circunflexo, diérese e euro.
- **Integração** — assenta no #198. O alinhamento de componentes por
  índices de ponto é recusado. A chamada de desenho está disponível em
  `kitty-gfx` e a integração com a interface gráfica fica pendente.

### [2026-12-01] — CODEX (Fase 11, consola PT-PT)

- **Feito** — o roadmap regista a integração já publicada do rato PS/2
  e do layout ISO PT-PT. O teste da shell em Ring 3 verifica cedilha,
  euro e chaveta por AltGr, além da composição de acentos e da edição.
- **Integração** — USB HID continua por implementar. O teste usa teclado
  PS/2 em QEMU e percorre a tradução, a consola e a shell reais.

### [2026-12-01] — CODEX (Fase 11, relatórios USB HID boot)

- **Feito** — descodificação de teclado e rato no crate interno
  `kitty-usb-hid`. O teclado distingue teclas e modificadores, guarda
  o último estado válido e fornece os eventos de libertação ao desligar.
- **Validação** — testes host e Miri, Clippy do crate e build
  `x86_64-unknown-none`. A CI usa a mesma matriz dos drivers de input.
- **Integração** — assenta no #192. Faltam o transporte USB, a enumeração
  e a entrega dos eventos ao objeto INPUT.

### [2026-12-01] — CODEX (Fase 11, descritores USB HID)

- **Feito** — identifica interfaces boot de teclado e rato, o valor
  de configuração, o endpoint interrupt IN e o descritor HID.
  Verifica os comprimentos e mantém os descritores separados por
  interface e configuração alternativa.
- **Validação** — testes host e Miri, Clippy do crate e build
  `x86_64-unknown-none`.
- **Integração** — assenta no #195. O controlador ainda precisa pedir os
  descritores, selecionar configuração e protocolo e entregar INPUT.

### [2026-11-30] — CODEX (API de memória partilhada em user space)

- **Feito** — `kitty-syscall` expõe `mem_create`, `mem_map`, `mem_unmap`
  e `mem_size`, com `MemoryAccess` e `MEMORY_KIND`. As assinaturas seguem
  a D-074. O mapeamento devolve o endereço base e preserva a gestão
  explícita do tempo de vida; a biblioteca não cria referências para
  memória que pode ser modificada por outro processo.
- **Validação local** — fmt e Clippy do workspace passaram. O Clippy
  também verificou a biblioteca e a shell com `init-image` no alvo
  `x86_64-unknown-none`. QEMU fica por validar na CI.
- **Integração** — ramo `codex/memory-syscall-wrappers` baseado em main.
  Seguem-se os wrappers de canais após estabilizar a interface do #162.
- **Proteções de segurança alteradas** — zero alterações no kernel,
  na ABI, nas permissões ou nos blocos `unsafe`.

### [2026-11-30] — CODEX (canais IPC em user space)

- **Feito** — `kitty-syscall` expõe as chamadas 19–21 com grants
  tipados, modo de receção explícito e os prefixos escritos nos
  buffers recebidos. Os argumentos passam pelo stub x86-64 existente.
- **Validação** — fmt e Clippy do alvo `x86_64-unknown-none`. Um
  executável Rust em Ring 3 criou canais, enviou bytes e transferiu
  um handle com direitos reduzidos. Verificou a receção não bloqueante
  e o fecho em UEFI debug e BIOS release com quatro CPUs.
- **Integração** — assenta no #175. O kernel conserva a validação de
  autoridade. O chamador passa a deter os handles recebidos.

### [2026-12-01] — CODEX (Fase 12, casos gerados para IPC)

- **Feito** — `cargo xtask test-ipc` corre 256 casos reproduzíveis
  num programa assinado em Ring 3. Cobre a fila, a transferência
  de MEMORY, o tamanho arredondado, os direitos, os mapeamentos e
  a retenção da mensagem quando a receção tem espaço insuficiente.
- **Integração** — assenta no #179, que agora usa a base do #169.
  A CI corre o teste em BIOS e UEFI release com quatro CPUs.
- **Proteções de segurança alteradas** — nenhum código do kernel
  foi alterado. O teste usa a mesma ABI que as aplicações.

### [2026-11-30] — CODEX (espera e relógio em user space)

- **Feito** — `kitty-syscall` documenta o relógio monotónico em
  nanossegundos e expõe `object_wait` com timeout tipado e máscara
  de prontidão validada. Uma duração finita nunca se confunde com
  o valor reservado para esperar sem limite.
- **Validação** — os testes host cobrem arredondamento e os extremos
  da máscara. Fmt e Clippy no host e no alvo freestanding passaram.
  Um executável Rust em Ring 3 verificou polling, bit 31 e intervalo
  monotónico em UEFI debug e BIOS release com quatro CPUs.
- **Integração** — assenta no #173. Os testes host ficam ligados à CI.

### [2026-11-30] — CODEX (descodificação D-077)

- **Feito** — `kitty_gfx::window_protocol` descodifica as mensagens de
  controlo e os pedidos da aplicação com tipos separados, sem alocações.
  Valida o tamanho exato, a versão, a quantidade de handles, os slots,
  os campos reservados, os retângulos e o texto permitido.
- **Validação local** — 43 testes no host e 43 em Miri. Fmt, Clippy do
  workspace e Clippy de `kitty-gfx` no alvo `x86_64-unknown-none`
  passaram. O alvo de fuzzing executou 2 167 613 casos com
  AddressSanitizer e fica ligado ao workflow de gráficos.
- **Integração** — ramo `codex/fase13-window-protocol` baseado na
  especificação do #166. O #162 precisa de revisão na transferência de
  INPUT: o caminho por canal não implementa a limpeza da fila prevista
  no contrato de troca de dono. O #163 depende do #162. O #167 tinha
  quatro checks QEMU em debug com falha.
- **Próximo passo** — codificar pedidos e eventos e ligar o protocolo
  ao compositor quando a interface de canais estiver pronta. O
  compositor fica responsável por validar os direitos e o tipo de cada
  handle, impor a ordem do HELLO e gerir janelas e buffers.
- **Proteções de segurança alteradas** — validação do formato antes de
  aplicar pedidos. Sem dependências ou blocos `unsafe` novos.

### [2026-11-30] — CODEX (codec D-077)

- **Feito** — codificação de controlo e pedidos e codificação e
  descodificação das respostas e eventos do compositor. Os tipos
  representam slots, estados de teclas e motivos de rejeição.
  As respostas conservam o serial e os eventos espontâneos usam zero.
- **Validação** — 46 testes de `kitty-gfx` no host e 46 em Miri.
  Fmt e Clippy no host e em `x86_64-unknown-none`. O fuzzing de ida
  e volta executou 1 905 287 casos com AddressSanitizer.
- **Integração** — assenta no #168. O codec trabalha sem alocações e
  não altera a ABI do kernel. Segue-se ligar o estado das sessões
  ao transporte e ao compositor.

### [2026-11-30] — CODEX (sessões e IDs de janela)

- **Feito** — a sessão do cliente exige um `HELLO` inicial e devolve
  `WELCOME` com o serial do pedido. A tabela guarda quatro janelas.
  Os identificadores têm geração por slot e um slot esgotado é retirado
  de circulação. O compositor pode recolher os recursos ao fechar a sessão.
- **Validação** — 49 testes de `kitty-gfx` no host e 49 em Miri.
  Passaram Fmt, Clippy no host e no alvo freestanding. Um executável
  Rust em Ring 3 trocou `HELLO`, `WELCOME`, `CREATE_WINDOW` e
  `WINDOW` por um canal real em QEMU UEFI debug e BIOS release.
- **Integração** — assenta no #177. A tabela já pode ser usada pelo
  compositor. Faltam o desenho, a gestão de buffers e o encaminhamento
  dos eventos de input.

### [2026-12-01] — CODEX (buffers D-077)

- **Feito** — os slots de janela acumulam dano por buffer, recortam
  os retângulos ao tamanho real e devolvem o slot anterior para
  `RELEASE` quando a nova imagem é apresentada. A sessão verifica
  o tamanho arredondado e permite até quatro mapeamentos por cliente.
- **Validação** — testes host e Miri cobrem limites, substituição
  antes do mapeamento, falha a mapear, dois slots pendentes e
  atualizações do buffer apresentado.
- **Integração** — assenta no #180. O transporte ainda tem de validar
  o tipo MEMORY e os direitos READ|MAP e fornecer mapeamentos só de
  leitura. A composição e a ligação ao DISPLAY continuam pendentes.
  Qualquer executável novo no initrd segue a assinatura D-084 (#188).

### [2026-12-01] — CODEX (geometria das janelas D-077)

- **Feito** — posiciona o conteúdo e a decoração abaixo da barra de
  topo, reserva largura para o nome confiável e aplica o limite de
  16 MiB. A resposta `WINDOW` coincide com o tamanho dos buffers.
- **Validação** — testes host e Miri cobrem um ecrã reduzido, valores
  extremos e a ligação entre geometria, resposta e `ATTACH_BUFFER`.
- **Integração** — assenta no #189. O compositor ainda precisa medir
  e desenhar o nome confiável e aplicar a geometria no framebuffer.

### [2026-12-01] — CODEX (fila de eventos D-077)

- **Feito** — fila ordenada de 32 mensagens, contrapressão enquanto
  houver respostas, fusão de movimentos consecutivos e notificações
  por geração de janela. Um envio falhado conserva o evento.
- **Validação** — testes host e Miri cobrem fila cheia, retry, ordem,
  mudanças de botões e destruição da janela.
- **Integração** — segue o PR de geometria na série da Fase 13.
  O transporte fornece o envio não bloqueante e encerra o canal
  quando a sessão fecha.

### [2026-12-02] — CODEX (integração dos PRs revistos)

- **Feito** — o #203 entrou em `main`. A integração conserva os commits
  dos 23 PRs restantes, incluindo as séries dependentes de xHCI,
  TrueType, IPC e compositor. As resoluções preservam os dois percursos
  de arranque AHCI/xHCI e os dois alvos de fuzzing gráficos.
- **Validação** — o `test-ipc` usa o mesmo empacotamento assinado que
  a shell e DISPLAY. A CI verifica a revisão integrada em BIOS e UEFI.
- **Pendências** — os ensaios físicos e o transporte de produção para
  NVMe e USB permanecem no roadmap.

### [2026-12-02] — CODEX (invalidação permanente de handles)

- **Feito** — ao fechar a última geração de uma posição, a tabela
  retira-a de circulação. Inserção, reserva e capacidade usam a mesma
  regra de reutilização. O formato dos handles mantém-se.
- **Validação** — o autoteste de arranque cobre a última geração,
  a invalidação e a recusa de reservas acima da capacidade. Passou em QEMU BIOS
  e UEFI release com quatro CPUs, assim como fmt e Clippy.

### [2026-12-02] — CODEX (montagem AHCI opt-in)

- **Feito** — a feature `ahci-disk-fs` permite a montagem só de
  leitura em `/disk` quando não há dispositivo virtio. O autoteste
  exercita o mesmo caminho do kernel.
- **Validação** — Clippy para o kernel com ambas as features e
  arranque release em QEMU BIOS e UEFI, com a montagem GPT/FAT32
  verificada usando só a feature de produção.
- **Pendente** — ensaio em hardware físico.

### [2026-12-02] — CODEX (scratchpads xHCI)

- **Feito** — a fila dimensiona a concessão DMA a partir de HCSPARAMS2
  e publica o array de scratchpads na entrada zero da DCBAA. A concessão
  inteira permanece ligada ao ciclo de paragem e reset da fila.
- **Validação** — 34 testes no host e em Miri, Clippy do driver e do
  núcleo com o autoteste. QEMU BIOS e UEFI confirmam o percurso de zero
  scratchpads. Os testes unitários cobrem as contagens não nulas.
- **Pendente** — ensaio em hardware que anuncie scratchpads, concessões
  maiores que o limite PCI atual, e endereçamento USB.

### [2026-12-02] — CODEX (janela de registos NVMe)

- **Feito** — o driver valida CAP para páginas de 4 KiB e o conjunto
  NVM. Calcula o tamanho da janela BAR0 até ao doorbell de conclusão
  e verifica que o par de registos cabe na concessão PCI.
- **Validação** — oito testes no host e em Miri, Clippy e compilação
  freestanding. Os testes cobrem o limite exato da janela e os maiores
  índices e strides anunciáveis.
- **Pendente** — API PCI para proteger MSI-X e PBA no BAR partilhado
  (#194), inicialização das filas e leitura de setores em QEMU.

### [2026-12-03] — CODEX (contexto de endereçamento USB 2)

- **Feito** — codificação do Input Context de Address Device para
  portas raiz USB 2, com os campos iniciais do slot e do endpoint 0.
  A velocidade é resolvida pelo identificador padrão ou pelas entradas
  PSI anunciadas pelo controlador.
- **Validação** — 37 testes do driver no host e em Miri, Clippy e
  arranque em QEMU BIOS e UEFI com teclado e rato emulados. Os testes cobrem contextos de 32 e 64 bytes
  e recusam portas, endereços DMA e buffers inválidos.
- **Pendente** — associar o contexto de saída ao slot, submeter o
  comando e enumerar os periféricos.

### [2026-12-03] — CODEX (Address Device em xHCI)

- **Feito** — submissão de Address Device com contextos e anel do
  endpoint zero retidos na concessão DMA. Um dispositivo de cada vez,
  com reutilização depois de Disable Slot e validação do estado final.
- **Validação** — 39 testes no host e em Miri, Clippy do workspace e
  endereçamento do teclado e rato em QEMU BIOS e UEFI. O teste respeita
  a recuperação de 10 ms após reset usando o contador de microframes.
- **Pendente** — GET_DESCRIPTOR, configuração dos endpoints HID e
  entrega dos relatórios a INPUT. NVMe depende da API PCI #194.

### [2026-12-03] — CODEX (GET_DESCRIPTOR inicial)

- **Feito** — pedido de oito bytes do descritor Device através do
  endpoint zero, com Setup, Data e Status TRBs e validação do evento
  de conclusão e dos campos recebidos.
- **Validação** — 40 testes no host e em Miri, Clippy do workspace e
  leitura dos descritores do teclado e rato em QEMU BIOS e UEFI.
- **Pendente** — atualizar o tamanho de pacote quando necessário,
  ler os descritores completos e configurar as interfaces HID.

### [2026-12-03] — CODEX (descritores completos USB 2)

- **Feito** — Evaluate Context para atualizar o tamanho de pacote,
  descritores Device completos e conjuntos Configuration até 1024 bytes.
  O anel reutiliza as entradas com ciclos e conserva a interface inicial.
- **Validação** — testes host e Miri cobrem limites, erros e reutilização
  dos anéis de transferência e eventos. QEMU BIOS e UEFI leem seis vezes
  a configuração do teclado e rato e confirmam as interfaces HID.
- **Pendente** — selecionar a configuração e o protocolo boot, configurar
  os endpoints interrupt e entregar os relatórios ao INPUT.

### [2026-12-03] — CODEX (seleção de configuração e protocolo HID)

- **Feito** — SET_CONFIGURATION e SET_PROTOCOL boot sobre o anel de
  controlo existente. Os pedidos sem dados usam Status IN e verificam
  a conclusão antes de reutilizar as entradas.
- **Validação** — 44 testes no host e em Miri, Clippy do workspace e
  seleção da configuração e protocolo do teclado e rato em BIOS/UEFI.
- **Pendente** — configurar endpoints interrupt, receber relatórios e
  entregar eventos a INPUT.

### [2026-12-03] — CODEX (endpoints interrupt e relatórios USB HID)

- **Feito** — Configure Endpoint para um endpoint interrupt IN USB 2 por
  dispositivo, publicação e polling de relatórios até 64 bytes, NAK e
  pacotes curtos, com verificação das conclusões e reutilização do anel.
- **Validação** — testes host/Miri cobrem formatos de contexto, intervalos,
  limites, conclusões inválidas e reutilização. O novo `test-usb-hid`
  injeta e descodifica 32 relatórios do teclado e 18 do rato em QEMU
  BIOS/UEFI; ambos os casos ficam incluídos na CI release.
- **Proteções** — memória dentro da concessão DMA existente; pedidos
  concorrentes recusados; erro de conclusão exige teardown. Sem unsafe novo.
- **Pendente** — serviço permanente de USB, ligação a INPUT, desconexão e
  ensaio físico. NVMe depende de #194; #211 continua em área do núcleo.

### [2026-12-03] — CODEX (USB HID para INPUT e layout PT-PT)

- **Feito** — `KeyboardInput` mapeia usages para os códigos físicos comuns,
  preserva modificadores e funde aliases; a integração do kernel publica
  teclas/texto no INPUT, converte o rato e repõe o estado ao desconectar.
- **Validação** — testes host/Miri incluem entradas inválidas, aliases,
  modificadores e layout PT-PT (`é`, `ç`, AltGr). O QEMU BIOS/UEFI passa
  50 relatórios pela integração e verifica o grant INPUT, texto PT-PT,
  isolamento da consola e limpeza da fila no fim.
- **Proteções** — a entrega usa exclusivamente `input::push_key` e
  `input::push`; sem unsafe nem dependências externas novos. O crate HID
  usa os tipos físicos do crate interno `kitty-ps2`.
- **Pendente** — serviço permanente, vários dispositivos simultâneos,
  leitura USB em Ring 3, repetição por temporizador e ensaio físico.
  #194 e #211 continuam em áreas do núcleo.

### [2026-12-03] — CODEX (dois dispositivos e pedidos interrupt simultâneos)

- **Feito** — até dois contextos USB 2, com estado, anéis e dados separados.
  Um pedido interrupt por dispositivo pode estar pendente. Eventos válidos
  de outro slot são preservados e verificados; comandos continuam serializados.
- **Validação** — QEMU BIOS/UEFI retém teclado e rato e recebe os relatórios
  do teclado enquanto o pedido do rato está pendente. Testes host/Miri
  alternam 100 conclusões e recusam cruzamento de ponteiros e DMA insuficiente.
- **Proteções** — região completa exigida antes do endereçamento, contexto
  devolvido apenas após Disable Slot e erro de leitura de contexto torna
  a fila inutilizável até teardown. Sem unsafe nem dependências novos.
- **Pendente** — serviço permanente com polling de todos os slots,
  desconexão, repetição por temporizador, Ring 3 USB e ensaio físico.

### [2026-12-03] — CODEX (posse dos registos na fila xHCI)

- **Feito** — `OwnedCommandQueue` conserva registos e DMA por valor,
  devolve ambos em erro e permite recuperar ambos após teardown. A API
  emprestada anterior continua disponível. O HAL delega registos por referência.
- **Validação** — testes host/Miri exercitam a posse e devolução dos recursos
  e todas as larguras e limites do HAL. O QEMU BIOS/UEFI passa os 50 relatórios
  pela fila com posse e verifica a libertação de DMA depois do reset.
- **Proteções** — sem unsafe nem alteração das permissões do hardware; o
  chamador continua a exigir paragem, quiescência PCI e reset antes de libertar.
- **Pendente** — ativar o serviço permanente, desconexão, repetição por
  temporizador, leitura USB em Ring 3 e ensaio físico.

### [2026-12-03] — CODEX (fila administrativa NVMe)

- **Feito:** `AdminQueue` possui 12 KiB DMA, com SQ/CQ de oito entradas e
  Identify Controller/Namespace. Valida CID/SQID/SQHD/fase/estado, usa
  polling limitado e invalida a fila em falha após começar o comando.
  Não publica dados parciais nem envia escritas ao disco.
- **Validação:** 432 testes do workspace; 17 NVMe no host e em Miri;
  fmt, Clippy workspace/kernel all-features/driver all-targets e build
  freestanding. QEMU 10 BIOS/UEFI debug/release e BIOS release com quatro
  CPUs: 40 Identify alternados, geometria, reutilização dos anéis e teardown.
  QEMU 8 BIOS/UEFI confirma recusa do BAR partilhado sem bus mastering.
- **PRs abertos:** `codex/fase9-nvme-admin`, para revisão e merge pelo Claude.
  #235 e #236 têm os 21 checks verdes; continuam abertas por instrução do utilizador.
- **Proteções de segurança alteradas:** sem unsafe nem dependências externas
  novos. A concessão é devolvida só após desativar o controlador e bus mastering.
  Falha de quiescência conserva a concessão. A proteção dos registos MSI-X
  permanece: BAR exclusivo apenas na fixture, partilhado recusado.
- **Bloqueado por / à espera do Claude:** #194 para mapear registos NVMe em
  BAR partilhado e #211 para a falha TLB/DISPLAY intermitente; revisão das PRs.
- **Próximo passo sugerido:** filas de I/O e leituras NVMe; contrato #194
  antes de ativar o controlador no percurso de produção.
- **Avisos:** QEMU 8.2 da CI não tem `msix-exclusive-bar`. O runner anuncia
  o caso DMA indisponível e testa a recusa; QEMU recente testa ambos. Miri
  tem job separado para o custo das filas DMA. Hardware físico pendente;
  as Fases 0–12 continuam em curso, sem declaração de conclusão a 100%.

### [2026-12-03] — CODEX (filas de I/O e leitura NVMe)

- **Feito:** `ReadQueue` possui DMA separada, usa CQ/SQ 1 com duas a oito
  entradas e lê um setor nativo de 512–4096 bytes. A fila administrativa
  negoceia o par e cria CQ antes de SQ; falhas parciais exigem teardown.
  Transporte SQ/CQ e validação de conclusões partilhados com Identify.
- **Validação:** 438 testes do workspace, 23 NVMe no host e em Miri;
  fmt, Clippy workspace/kernel all-features/driver all-targets e build
  freestanding. QEMU 10 BIOS/UEFI debug/release e BIOS release com quatro
  CPUs: 512/4096 bytes por setor, último LBA, limites e DMA devolvida.
  O ensaio administrativo anterior e a recusa do BAR em QEMU 8 passam.
- **PRs abertos:** `codex/fase9-nvme-read`, sobre `codex/fase9-nvme-admin`
  (#237). Deixar para revisão e merge pelo Claude; integrar #237 primeiro.
- **Proteções de segurança alteradas:** sem unsafe/dependências novos.
  Só expõe NVM Read; confirma fase/CID/SQID/SQHD/estado e conserva o destino
  em erro, incluindo leitura parcial de DMA. Recusa conclusões administrativas
  na fila de I/O. Teardown confirma disable e quiescência PCI antes de
  libertar as duas concessões; falha conserva-as.
- **Bloqueado por / à espera do Claude:** #194 para o BAR NVMe partilhado,
  #211 para a falha TLB/DISPLAY intermitente e revisão/merge das PRs abertas.
- **Próximo passo sugerido:** adaptar ReadQueue a ReadSectors e verificar
  GPT/FAT32; depois controlador persistente e montagem em Ring 3.
- **Avisos:** o QEMU 8.2 da CI só verifica a recusa do BAR; os testes DMA
  exigem QEMU com BAR exclusivo até existir #194. O controlador continua
  limitado a uma fila e um pedido pendente. Hardware físico ainda pendente;
  as Fases 0–12 continuam em curso e não estão declaradas a 100%.

### [2026-12-03] — CODEX (NVMe para GPT/FAT32/VFS)

- **Feito:** adaptação local de ReadQueue a ReadSectors, geometria estável,
  pré-validação dos intervalos e leituras serializadas. O verificador comum
  percorre NVMe → setores → GPT → FAT32/VFS e lê o ficheiro fragmentado,
  lista o diretório, verifica EOF e conserva a montagem no ficheiro partilhado.
- **Validação:** 438 testes do workspace, fmt e Clippy workspace/kernel
  all-features. QEMU 10 BIOS/UEFI debug/release e BIOS release com quatro CPUs:
  GPT primária, só a cópia de reserva, ambas inválidas e BAR MSI-X recusado.
  Os casos inválidos exigem cleanup completo antes do pânico esperado.
  A leitura nativa anterior continua a passar; QEMU 8 confirma a recusa do BAR.
  O driver não foi alterado; a #238 tem os 22 checks verdes, incluindo Miri.
- **PRs abertos:** `codex/fase9-nvme-storage`, sobre a #238, para revisão
  e merge pelo Claude depois da cadeia #237 → #238. #239 corrige os mirrors
  e timeouts do instalador da CI; a instalação real já passou num job.
- **Proteções de segurança alteradas:** sem unsafe nem dependências novas.
  Fixture só de leitura; limites verificados antes de comandos e concessões
  devolvidas apenas após disable e quiescência PCI. Não altera a proteção MSI-X.
- **Bloqueado por / à espera do Claude:** #194, #211 e revisão/merge das PRs.
- **Próximo passo sugerido:** controlador NVMe persistente e montagem opt-in
  em /disk, com concessões retidas e handles de processos em Ring 3.
- **Avisos:** ensaio de FS limitado a setores nativos de 512 bytes; o driver
  suporta até 4096. O QEMU 8.2 da CI só verifica a recusa; QEMU com BAR
  exclusivo executa os casos DMA. Não instala ainda um mount permanente.
  A validação física continua pendente e a meta das Fases 0–12 permanece ativa.

### [2026-12-04] — CODEX (NVMe persistente e montagem /disk)

- **Feito:** feature opt-in `nvme-disk-fs` retém função PCI, registos,
  fila administrativa e fila de leitura. Namespace 1 do primeiro NVMe,
  após virtio/AHCI, fornece setores à montagem GPT/FAT32 existente em /disk.
  Uma tentativa por boot; Drop conserva ou devolve corretamente as duas
  concessões também em configuração parcial.
- **Validação:** 438 testes do workspace, fmt e Clippy workspace/kernel
  all-features/feature de produção. QEMU 10 BIOS/UEFI debug/release e BIOS
  release com quatro CPUs: GPT primária e de reserva, dois processos em
  Ring 3, direitos/caminhos/EOF, dois leitores do kernel e revogação com E_IO
  sem cópia para o processo. Verificados retorno de seis páginas e ausência
  de novas fugas. Formato nativo 4 KiB e BAR protegido recusados com limpeza.
  QEMU 8 conserva o caso protegido; o ensaio transitório GPT/FAT32 passa.
- **PRs abertos:** `codex/fase9-nvme-disk-fs`, sobre a #240, para revisão e
  merge pelo Claude. #237, #238, #239 e #240 já têm todos os checks verdes.
- **Proteções de segurança alteradas:** sem unsafe nem dependências novas.
  Limites verificados antes de I/O; lock por setor; controlador retirado
  da vista global antes do teardown; sem reutilização posterior. Falha de
  quiescência conserva as páginas. Não contorna a proteção MSI-X.
- **Bloqueado por / à espera do Claude:** #194, #211 e revisão/merge das PRs.
  O mount em proc::fs ainda usa 512 para os LBAs da GPT; formatos nativos
  maiores são explicitamente recusados neste backend.
- **Próximo passo sugerido:** tornar o tamanho GPT do mount dependente do
  leitor no núcleo e validar fixtures nativas maiores, além de hardware físico.
- **Avisos:** setores nativos de 512 bytes, primeiro NVMe e namespace 1.
  A feature requer uma raiz initrd. Polling limitado, uma fila e um comando
  pendente; apenas leitura. Hardware físico pendente; meta 0–12 continua ativa.

### [2026-12-04] — CODEX (fixtures GPT/FAT32 por tamanho nativo)

- **Feito:** o gerador usa o tamanho nativo para os LBAs GPT e para os
  setores e clusters da FAT32. Suporta 512, 1024, 2048 e 4096 bytes. As
  imagens raw são esparsas. As quatro variantes anteriores de 512 bytes
  (raw/USTAR, primária/reserva) foram comparadas byte a byte.
- **Validação:** o teste de host usa os parsers reais para recuperar pela
  GPT de reserva e ler o ficheiro fragmentado nos quatro tamanhos. Confirma
  também a rejeição de um tamanho GPT incorreto e de ambas as assinaturas
  inválidas. O runner NVMe exercita 512 e 4096 bytes e exige o retorno de
  DMA em caso de metadados inválidos. O teste de host corre na CI mesmo
  quando o QEMU disponível só consegue verificar a recusa do BAR.
- **PRs abertos:** `codex/fase9-native-sector-fixtures` sobre a #241, que
  tem os 22 checks verdes. A revisão e os merges ficam com o Claude.
- **Proteções de segurança alteradas:** sem unsafe novo. Os ensaios usam
  imagens sintéticas só de leitura e preservam a recusa do BAR partilhado.
- **Bloqueado por / à espera do Claude:** #242 para usar o tamanho nativo
  no mount de processos, #194 para BAR partilhado e #211 para TLB/DISPLAY.
- **Próximo passo sugerido:** usar as fixtures no teste persistente de
  processos depois do ajuste da #242. O teste isolado já usa tamanho nativo.
- **Avisos:** o mount persistente ainda exige 512 bytes. A validação física
  e a integração em main continuam pendentes.

### [2026-12-04] — CODEX (correção da CI da #243)

- **Feito:** os cinco testes de integração das fixtures indicam explicitamente
  que exigem Python e o sistema de ficheiros do host. São ignorados pelo Miri
  isolado, tal como os testes existentes do xtask que usam serviços do host.
- **Validação:** `cargo test -p xtask --locked` passou os 26 testes unitários
  e as cinco fixtures. `cargo miri test -p xtask --locked` passou os 22 testes
  compatíveis e apresentou o motivo para os testes ignorados. Clippy all-targets
  do xtask e fmt passaram.
- **PRs abertos:** atualização da #243, para revisão e merge pelo Claude.
- **Proteções de segurança alteradas:** a execução Miri conserva o isolamento.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** acompanhar os checks da #243 e a alteração de
  geometria pedida na #242 antes de ativar o mount nativo de 4 KiB.
- **Avisos:** os parsers continuam cobertos pelo Miri nos respetivos crates.

### [2026-12-04] — CODEX (escrita e flush NVMe explícitos)

- **Feito:** `ReadQueue::into_writable` entrega uma `WriteQueue` que escreve
  um setor nativo com cópia privada em DMA, lê de volta e envia NVM Flush.
  A fila persistente de /disk conserva a API de leitura. D-159 e o contrato
  distinguem conclusão de Write de persistência e resultados desconhecidos.
- **Validação:** 447 testes do workspace, incluindo 27 NVMe no host; fmt e
  Clippy workspace, kernel all-features, features de teste com qemu-exit,
  feature de produção e xtask all-targets. Build no_std do driver. O job Miri
  dedicado inclui os novos testes de escrita, flush, limites e falhas.
  QEMU 10 BIOS/UEFI debug/release e BIOS release com quatro CPUs confirmam
  25 escritas, flush, read-back, recusa de backend só de leitura e teardown
  das duas concessões. O host compara a imagem inteira depois de sair do
  QEMU. Regressão GPT/FAT32 nativa passou; QEMU 8 conserva o caso protegido
  e anuncia os casos saltados por não expor BAR exclusivo.
- **PRs abertos:** `codex/fase9-nvme-write` sobre a #243. A #243 tem os 22
  checks verdes. A combinação local da #243 com #236/#235 (6dda779) passou
  em BIOS/UEFI release: INPUT em Ring 3, repetição, hotplug e /disk NVMe.
  Os merges e a revisão humana continuam com o Claude.
- **Proteções de segurança alteradas:** sem unsafe ou dependências externas.
  Limites antes de I/O; staging integral antes do doorbell; falha de staging,
  submissão ou conclusão inutiliza a fila. Sem rollback ou retry automático.
  O runner cria uma imagem descartável e recusa --disk externo. Não altera
  as capacidades de user space nem a proteção do BAR MSI-X.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** abstração de escrita por setores e política de
  persistência/erros antes de modificar FAT32 e expor escrita por handles.
  Validar hardware físico nas áreas em que o roadmap o exige.
- **Avisos:** esta PR é a primitiva de bloco; FAT32 e VFS ainda só leem.
  Escritas e flush podem falhar após modificar o disco. Só libertar DMA com
  controlador e bus mastering parados; falha exige quarentena. Meta 0–12 ativa.

### [2026-12-04] — CODEX (vista exclusiva de escrita por bytes)

- **Feito:** `WriteSectors` define escrita de setores e flush; `WriteAt` e
  `SectorWriter` adaptam para bytes, com geometria fixa e posse do backend.
  Pré-validação do pedido inteiro antes de I/O; read/modify/write apenas dos
  extremos parciais e lote sem leituras para a parte alinhada. Falhas durante
  write/flush inutilizam a vista e bloqueiam novas leituras e escritas.
- **Validação:** 452 testes do workspace. Os 18 testes de armazenamento passam
  também em Miri (incluindo os cinco novos): 512/1024/2048/4096 bytes nativos,
  preservação de todos os bytes fora do pedido, limites/overflow/EOF vazio,
  batching, falhas em cada etapa e flush sem retry/rollback implícitos. Clippy
  workspace/xtask all-targets/kernel all-features/features reais de teste,
  fmt e build no_std passaram. QEMU 10 BIOS/UEFI debug/release e BIOS release
  com quatro CPUs verificam a vista sobre NVMe; o host compara a imagem
  inteira, incluindo vizinhos das escritas parciais. Backend só de leitura e
  BAR MSI-X protegido continuam cobertos; QEMU 8 mantém o caso protegido.
- **PRs abertos:** `codex/fase9-storage-writer` sobre a #244, para revisão e
  merge pelo Claude. Os 27 testes NVMe da #244 passaram localmente em Miri;
  a respetiva descrição foi atualizada com esse resultado.
- **Proteções de segurança alteradas:** sem unsafe ou dependências externas.
  O dono tem de excluir outros aliases de escrita durante read/modify/write;
  a adaptação de teste possui um empréstimo exclusivo da fila. Sem crescimento,
  novas syscalls ou direitos de user space. Contrato e limites em D-160,
  INTERFACES e SECURITY. Recuperar o backend após falha serve para teardown.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** operações FAT32 de escrita com validação completa
  da cadeia e política explícita para falhas/persistência antes de expor escrita
  através de handles; continuar a validação física exigida no roadmap.
- **Avisos:** não há atomicidade de vários setores, rollback, retry nem flush
  automático. FAT32 e VFS mantêm-se só de leitura. As fases 0–12 não estão
  concluídas enquanto houver pendências, validação física e integração em main.

### [2026-12-04] — CODEX (auditoria de posse dos clusters FAT32)

- **Feito:** `audit_allocations` reclama as cadeias alcançáveis num bitmap,
  deteta clusters repetidos e ciclos entre ficheiros e diretórios, e verifica
  o comprimento declarado dos ficheiros. Reclama a cauda dos diretórios mesmo
  após um marcador de fim. Limites explícitos cobrem o volume/bitmap, a pilha
  iterativa e todos os registos brutos, incluindo os ignorados pelo parser.
  Cache FAT de 512 bytes, com regressão de leituras e passagem entre blocos.
- **Validação:** 460 testes do workspace. Os 22 testes FAT32 foram cobertos
  por Miri (suite de 21 e novo caso da cache em separado). Sete testes novos
  cobrem cruzamentos, ciclos, tamanhos, limites, registos apagados/dot, erros
  de leitura e a cache. Fixture real validada nos quatro tamanhos nativos no
  host; ASan/fuzzing fez 117171 execuções sem falhas em 21 segundos. Clippy
  workspace/kernel all-features/xtask all-targets, fmt de workspace/fuzz e
  build no_std passaram. QEMU 10 BIOS/UEFI debug/release e BIOS release com
  quatro CPUs: GPT primária/reserva, recusa de dois ficheiros com a mesma
  cadeia em 512/4096 bytes e cleanup das duas concessões antes do panic.
  QEMU 8 conserva a recusa do BAR protegido e anuncia os restantes skips.
- **PRs abertos:** `codex/fase9-fat32-allocation-audit` sobre a #245, para
  revisão e merge pelo Claude. #244 e #245 têm os 22 checks verdes cada uma.
- **Proteções de segurança alteradas:** sem unsafe ou dependências externas.
  A auditoria é só leitura; o relatório não concede direitos e fica inválido
  se os metadados mudarem. D-161, INTERFACES e SECURITY explicam o âmbito.
  A fixture cruzada é sintética e continua só de leitura no QEMU.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** uma montagem FAT32 com escrita deve conservar a
  posse exclusiva da fonte auditada e manter as invariantes ao escrever.
  Começar pela substituição de bytes de ficheiros existentes, sem mudar a
  alocação, respeitando o atributo só de leitura e erros/persistência; expor
  escrita por handles apenas com o contrato e direitos do núcleo.
- **Avisos:** não audita alocações inalcançáveis, espelhos ou volume limpo,
  não repara metadados e não torna FAT32/VFS graváveis. A meta ativa passou
  a Fases 0–13; validação física, compositor, revisão humana, CI e integração
  em main continuam necessárias para a conclusão integral.

### [2026-12-04] — CODEX (vista GPT gravável explícita)

- **Feito:** `Gpt<R: WriteAt>::into_writable_partition` transfere tabela/fonte
  para uma `WritablePartitionView` limitada a uma partição. Recusa o bit 60
  de só leitura de forma conservadora para todos os tipos. Partição inexistente
  ou só de leitura devolve GPT/fonte intactas, sem I/O. As vistas anteriores
  mantêm a API de leitura. Falhas durante write/flush inutilizam a vista.
- **Validação:** 464 testes do workspace e 22 de armazenamento em Miri. Quatro
  testes novos cobrem 512/1024/2048/4096 bytes nativos, comparação de toda a
  imagem (MBR/GPT e vizinhos intactos), limites/overflow/EOF vazio, recusa sem
  I/O, nova escolha de partição e falhas com resultado incerto sem retry/flush
  implícitos. Clippy workspace/kernel all-features, fmt e build no_std passaram.
  A integração QEMU da futura escrita FAT32 usará esta interface; esta etapa
  foi validada como biblioteca no host/Miri.
- **PRs abertos:** `codex/fase9-gpt-writable-view` sobre a #246. #244/#245 têm
  todos os checks verdes; a CI da #246 está a ser acompanhada.
- **Proteções de segurança alteradas:** sem unsafe, dependências externas,
  syscalls ou direitos de user space. Pedidos completos pré-validados antes
  de I/O, GPT consumida para posse exclusiva da fonte e fail-closed após falhas.
  `into_inner` serve para teardown, sem flush, rollback ou paragem de DMA.
  D-162, INTERFACES e SECURITY documentam o contrato.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** FAT32 gravável com posse exclusiva. Antes de
  permitir overwrite: verificar volume limpo/sem erro em FAT[1], espelhos
  coerentes para as entradas endereçáveis e a auditoria de alocações. Antes
  da primeira escrita, limpar o bit clean-shutdown nas FAT ativas/espelhadas
  e fazer flush. O overwrite deve respeitar READ_ONLY do ficheiro, não mudar
  tamanho/alocação e marcar ARCHIVE conservadoramente antes dos dados.
  `flush` confirma dados mas não marca o volume limpo. Um finish explícito
  deve confirmar dados, restaurar clean-shutdown e confirmar os marcadores;
  Drop não deve fazer I/O. Falhas tornam a montagem inutilizável, sem retry.
- **Avisos:** bit 60 é convencional/específico do tipo GPT e é tratado
  conservadoramente, sem alegar semântica universal. FAT32/VFS continuam só
  de leitura. Meta 0–13 ativa; faltam escrita de ficheiros, compositor,
  hardware físico, revisão humana e integração em main.

### [2026-12-04] — CODEX (overwrite FAT32 com ciclo dirty/clean)

- **Feito:** `WritableFat32` consome uma fonte WriteAt exclusiva após auditoria,
  estado FAT[1] limpo/sem erro e comparação dos blocos FAT espelhados endereçáveis.
  Overwrite de ficheiros existentes, sem mudar tamanho/alocação/timestamps,
  respeita READ_ONLY e marca ARCHIVE antes dos dados. Dirty markers nas FAT
  relevantes são confirmados antes de dados/ARCHIVE. Flush não marca limpo;
  finish confirma dados, restaura clean-shutdown e confirma os marcadores.
- **Validação:** 472 testes do workspace; 29 testes FAT32 cobertos em Miri,
  incluindo sete novos com falhas em cada etapa dirty/ARCHIVE/dados/finish,
  erro de leitura após escrita parcial, inactive FAT e source teardown sem
  clean/flush implícitos. Imagens reais de 512/1024/2048/4096 bytes, com GPT
  primária/reserva, usam a vista GPT gravável, sync_data, ficheiro fragmentado,
  finish, nova conversão gravável e comparação byte a byte da imagem inteira.
  Fuzzing ASan de leitura + overwrite/flush/finish: 48837 execuções sem falhas
  em 21 segundos. Clippy workspace/kernel all-features/xtask all-targets,
  fmt workspace/fuzz e build no_std passaram. Regressões de leitura NVMe em
  QEMU 10 BIOS release e UEFI debug passaram, incluindo a recusa de clusters
  cruzados e retorno de DMA. O overwrite sobre NVMe/QEMU é o passo seguinte.
- **PRs abertos:** `codex/fase9-fat32-overwrite` sobre a #247. #246 e #247
  têm os 22 checks verdes. Revisão humana e merges continuam com o Claude.
- **Proteções de segurança alteradas:** sem unsafe, dependências externas,
  syscalls ou direitos de user space. Pedidos fora do tamanho/readonly recusados
  antes de I/O; falhas de mutação/flush inutilizam a montagem. Ficheiros
  emprestados impedem escrita simultânea; sem Arc de ficheiros no escritor.
  A montagem não acrescenta flush/mark-clean ao Drop do backend. Sem rollback,
  retry ou promessa de atomicidade multi-setor; D-163 e interfaces documentadas.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** integrar um ensaio NVMe de escrita FAT32 em imagens
  descartáveis, em 512/4096 bytes e BIOS/UEFI. Adaptar WriteQueue a SectorWriter,
  consumir GPT com into_writable_partition e usar into_writable/overwrite/finish.
  Verificar bytes no host, clean remount, recusa de volume sujo/espelho divergente,
  clusters cruzados, ficheiro/partição/backend só de leitura e teardown DMA.
  Depois, definir a interface VFS e pedir a ligação de FILE WRITE ao núcleo.
- **Avisos:** os mounts e handles de produção continuam só de leitura. Não há
  criação/crescimento/remoção ou atualização de timestamps, nem journal/reparação.
  Um finish falhado não promete o estado on-disk dos marcadores; dados são
  confirmados antes de tentar marcar limpo. O disco encheu durante o link do
  fuzzer: caches antigas foram limpas e a execução seguinte passou. Meta 0–13
  ativa; compositor, hardware físico e integração final continuam pendentes.

### [2026-12-04] — CODEX (overwrite FAT32 sobre NVMe em QEMU)

- **Feito:** runner `test-nvme-fat-write` e features qemu-exit dedicadas usam
  WriteQueue → SectorWriter → partição GPT gravável → WritableFat32. O ficheiro
  começa sem ARCHIVE; onze bytes atravessam dois clusters fragmentados. Verifica
  read-back, flush, finish/remount e uma variante largada após flush sem finish,
  cuja nova montagem gravável tem de recusar o volume sujo.
- **Validação:** 473 testes do workspace. Xtask: 26 unitários + oito fixtures
  nativas passaram; Miri passou os 22 compatíveis, com os quatro unitários de
  serviços do host e oito fixtures Python/ficheiros ignorados explicitamente.
  QEMU 10 BIOS/UEFI debug/release e BIOS release com quatro CPUs passaram em
  512/4096 bytes: primária/reserva, volume sujo, espelhos divergentes, clusters
  cruzados, ficheiro/partição/backend só de leitura, BAR protegido e montagem
  sem finish. Cada caso DMA exige cleanup; o host compara a imagem inteira.
  QEMU 8 BIOS/UEFI verificou o BAR protegido, com skips explícitos dos casos
  que exigem BAR exclusivo. Regressão do runner NVMe write/flush passou em
  BIOS release. Clippy workspace/kernel all-features/features reais/xtask
  all-targets e fmt passaram. A CI inclui o novo runner e as flags são testadas
  no host mesmo quando o QEMU disponível não executa os casos DMA.
- **PRs abertos:** `codex/fase9-nvme-fat-overwrite` sobre a #248, que tem os
  22 checks verdes. Revisão humana e merges continuam com o Claude.
- **Proteções de segurança alteradas:** sem unsafe, dependências externas,
  direitos ou serviço persistente de escrita. Runner cria os próprios discos
  e recusa --disk/--initrd. A proteção MSI-X mantém-se e falhas do backend têm
  de inutilizar a montagem, sem novas operações ou retry. Testes não mascaram
  intervalos da imagem ao comparar dados, GPT, metadados e vizinhos.
- **Firmware:** com KITTY_OVMF sem VARS, OVMF criou NvVars na FAT antes do
  kernel. KITTY_OVMF_VARS permite agora o template correspondente e o xtask
  copia-o para armazenamento privado por boot; o runner exige VARS em UEFI.
  OVMF também repara a GPT primária de discos graváveis. Só quando o kernel
  reporta uma primária validada, o oracle UEFI de reserva é regenerado como
  GPT canónica completa. BIOS e testes UEFI só de leitura continuam a exigir
  recuperação pela reserva. As duas interferências foram observadas nas
  comparações integrais e estão documentadas em BUILDING/INTERFACES.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** preparar tokens de ficheiro para o VFS gravável,
  sem manter SharedFile/Arc de uma FAT32 de fonte imutável enquanto se escreve.
  Tokens privados devem ter identidade da montagem, validada antes de I/O;
  uma geração monotónica com recusa de overflow evita ABA sem expor endereços.
  A montagem retém posse exclusiva e cada operação deve ser serializada pelo
  dono. Depois definir a interface VFS e pedir a ligação FILE WRITE ao núcleo,
  incluindo cópia privada de dados, direitos, erro/poison e revogação.
- **Avisos:** produção e handles de processos continuam só de leitura. Os
  ensaios são transitórios. Não há criação/crescimento/remoção, timestamps,
  journal ou reparação. Hardware físico e compositor/integração da Fase 13
  continuam pendentes; meta 0–13 ativa.

### [2026-12-04] — CODEX (chaves de ficheiro FAT32 sem fonte)

- **Feito:** FileKey privado contém geração da montagem, metadados fixos,
  checkpoints e um hint atómico índice/cluster, sem fonte nem Arc de Fat32.
  open_file resolve/valida uma vez; read_file/overwrite_file exigem o dono
  vivo. try_clone copia metadados de forma falível. Toda a operação recusa
  identidades estrangeiras/anteriores antes de I/O, mesmo vazia ou no EOF.
  A geração global recusa overflow e nunca reutiliza identidades. Overwrite
  relê apenas os atributos e aceita a alteração esperada de ARCHIVE; outras
  alterações inutilizam a montagem. A API por caminho mantém uma só lookup.
- **Validação:** 480 testes do workspace; 36 testes FAT32 nativos e os mesmos
  36 em Miri (138 s); 65 785 execuções do fuzzer FAT32 com ASan em 21 s.
  Clippy FAT32 all-targets, workspace, kernel all-features/features reais e
  xtask all-targets, build FAT32 no_std, fmt e diff-check passaram. QEMU 10
  BIOS/UEFI debug/release passou a matriz NVMe/FAT32 de 512/4096 bytes, com
  leitura dos dados atuais pela chave original após overwrite pela cópia,
  recusa de chaves após finish/remount e comparação da imagem inteira.
  A mesma matriz BIOS release passou com quatro CPUs.
- **PRs abertos:** codex/fase9-fat32-file-keys sobre a #249, que tem os 22
  checks verdes. Revisão humana e merges continuam com o Claude.
- **Proteções de segurança alteradas:** sem unsafe, crates externos ou
  permissões de processos. Chaves não são capacidades e não autorizam I/O
  sem o dono. Uma chave antiga, mesmo clonada, não volta a ficar válida.
  Poison bloqueia operações antes de tocar na fonte. Testes cobrem limites,
  READ_ONLY, ARCHIVE, atributos inesperados, falhas de escrita, fontes
  estrangeiras, geração concorrente/esgotada e checkpoints de procura.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das PRs.
- **Próximo passo sugerido:** adaptar a interface VFS a chaves sem empréstimo
  e preparar issue para FILE WRITE no núcleo. O dono/serviço deve serializar
  pedidos sem manter IRQs desligadas durante I/O; copiar os dados de user
  space para um buffer privado limitado antes da operação, verificar WRITE
  e revogar chaves/handles após shutdown. Duplicar handles pode partilhar o
  objeto do núcleo em vez de copiar os checkpoints.
- **Avisos:** alocação, tamanho e READ_ONLY permanecem fixos. Futuras APIs
  de resize/delete/atributos terão de revogar ou atualizar chaves; exclusão
  de escritores externos continua obrigatória. Produção/handles continuam
  só de leitura, sem criação/crescimento/remoção ou journal. Hardware físico,
  compositor, revisão humana e integração final pendentes; meta 0–13 ativa.

### [2026-12-04] — CODEX (adaptador VFS gravável com chaves próprias)

- **Feito:** WritableFileSystem: FileSystem usa Key: FileKey sem fonte ou
  empréstimo da montagem. open_key/read_key/overwrite_key/flush delegam no
  dono FAT32 e preservam identidade, limites, atributos, erros e poison.
  FileKey só expõe metadados; não é capacidade. O FileSystem emprestado de
  WritableFat32 conserva open/read_dir existentes e exclui escrita enquanto
  os ficheiros/iteradores emprestados vivem. O adaptador não aloca nem cria
  locks. Dependência nova apenas do crate interno kitty-storage; os dois
  lockfiles foram atualizados. O ensaio NVMe agora usa os traits VFS e exige
  marcador próprio de sucesso, além de geração/clone e imagem integral.
- **Validação:** 484 testes do workspace. Os 17 testes VFS passaram no host
  e em Miri (57 s), incluindo uso genérico, dados atuais após escrita,
  caminhos canónicos/erros, EOF/limites, READ_ONLY, fonte estrangeira/remount e
  falhas de write/flush com poison nas duas interfaces. Clippy workspace,
  VFS/xtask all-targets, kernel all-features/features reais, build VFS no_std,
  fmt do workspace/fuzz e diff-check passaram. QEMU 10 BIOS/UEFI
  debug/release passou a matriz NVMe/FAT32 completa de 512/4096 bytes via VFS, com
  recusa dos negativos e comparação da imagem inteira. A mesma matriz
  BIOS release passou com quatro CPUs.
- **PRs abertos:** codex/fase9-vfs-file-keys sobre a #250. A #250 continua
  aberta para revisão humana e merge do Claude; não houve merges remotos.
- **Proteções de segurança alteradas:** sem unsafe, crates externos, ABI ou
  direitos novos. ReadOnlyFile/SharedFile mantêm-se imutáveis e não podem
  escrever. O novo contrato obriga o dono vivo e input privado estável;
  output de leitura só se consome no sucesso. Flush deixa o volume sujo;
  finish/teardown continuam explícitos e específicos do backend.
- **Bloqueado por / à espera do Claude:** #194, #211, #242 e integração das
  PRs. Pedido para contrato/ligação FILE WRITE preparado para a parte do
  núcleo; o serviço RW persistente continua a faltar na parte do Codex.
- **Próximo passo sugerido:** definir ABI de escrita/flush e interface de
  pedidos/conclusões para um dono exclusivo com fila limitada e espera
  bloqueante/killable; Codex implementa driver/worker nas suas áreas. Não
  converter o Disk global readonly/Copy em fonte gravável nem usar um
  IrqSpinLock exterior durante polling. Verificar WRITE, copiar input
  integralmente antes de I/O e revogar pedidos/handles antes de teardown.
- **Avisos:** produção e handles continuam só de leitura. Sem criação,
  crescimento/remoção ou journal. Hardware físico, compositor, revisão
  humana e integração final pendentes; meta 0–13 ativa. O xtask procura o
  target dentro do worktree: o cache partilhado local exige um symlink
  target para executar QEMU; não há alteração de código por essa configuração.
