# Interfaces partilhadas

Traits, funções e tipos que um lado usa do outro. **Qualquer alteração aqui
exige atualizar este ficheiro no mesmo PR.** Cada entrada diz quem a
fornece, quem a usa e o estado (ESTÁVEL / INSTÁVEL / PLANEADA).

---

## Disponíveis hoje

### `kprint!` / `kprintln!` — ESTÁVEL
Fornece: CLAUDE (`kernel/src/console/`). Usa: todos.
Escrevem em todas as consolas (série + framebuffer). Mesma sintaxe que
`print!`/`println!`. **Não formatar endereços do kernel** (`{:p}`, `{:#x}`
de ponteiros) em mensagens que o user space possa ver.

### `console::debug_print(format_args!(…))` — ESTÁVEL
Fornece: CLAUDE. Usa: todos, para mensagens com endereços do kernel.
Escreve **só** na porta série (nunca no ecrã) e nunca bloqueia no lock da
consola. Ver D-023.

### `trait Console` — INSTÁVEL
Fornece: CLAUDE. Implementa: CODEX (drivers de consola).
```rust
pub trait Console: Send {
    /// Writes UTF-8 text. Characters the device cannot show are replaced.
    fn write_str(&mut self, s: &str);
}
```
Registo: `console::register(Box<dyn Console>)` (precisa do heap, já
disponível depois de `mm::heap::init`). A consola registada passa a receber
todo o output do kernel.

### `sync::SpinLock<T>` — INSTÁVEL
Fornece: CLAUDE (`kernel/src/sync/`). Usa: todos.
```rust
impl<T> SpinLock<T> {
    pub const fn new(value: T) -> Self;
    pub fn lock(&self) -> SpinLockGuard<'_, T>;
    pub fn try_lock(&self) -> Option<SpinLockGuard<'_, T>>;
}
```
**Não** desativa interrupções: só para dados que nenhum handler de
interrupção toca. Para o resto, `IrqSpinLock` (abaixo).

### `mm::PhysAddr` / `mm::VirtAddr` — ESTÁVEL
Fornece: CLAUDE (`kernel/src/mm/addr.rs`). Usa: todos.
`PhysAddr::new(u64) -> Option<PhysAddr>` (rejeita bits acima de 51),
`VirtAddr::new(u64) -> Option<VirtAddr>` (rejeita endereços não canónicos),
`as_u64`, `align_down`, `VirtAddr::is_user`. Nunca passar endereços como
`u64` solto entre módulos.

### `arch::x86_64::port::Port<T>` — ESTÁVEL
Fornece: CLAUDE. Usa: CODEX (camadas de hardware dos drivers).
```rust
impl<T: PortWidth> Port<T> {          // T = u8 | u16 | u32
    pub const unsafe fn new(port: u16) -> Self;
    pub fn read(&self) -> T;
    pub fn write(&self, value: T);
}
```
Contrato de `new`: nenhum acesso a esta porta pode violar a segurança de
memória (ex.: programar DMA). Cada `Port::new` precisa de `// SAFETY:` e de
entrada em `docs/UNSAFE.md`.

### `boot_info::{BootInfo, FrameBuffer}` — INSTÁVEL
Fornece: CLAUDE. Uso interno do núcleo; os drivers não recebem estes tipos
diretamente.

### Empréstimo do framebuffer no arranque — INSTÁVEL

Com a feature `boot-splash`, o núcleo empresta a `devices::splash::show`
uma referência mutável ao framebuffer validado, antes de inicializar a
consola. O empréstimo acaba antes de transferir a propriedade do
framebuffer para a consola. O driver usa apenas a geometria e as
operações seguras de desenho. O temporizador PIT é reclamado pela
concessão legada documentada, enquanto as interrupções estão desligadas.
A concessão termina antes da inicialização das interrupções e do
temporizador do scheduler.

### Teste de arranque — ESTÁVEL
Fornece: CLAUDE (`xtask`). Mantém: CODEX.
`cargo xtask test [--bios] [--release]` compila o kernel com a feature
`qemu-exit`, arranca o QEMU sem ecrã, guarda a série em
`build/serial-test.log` e passa se o QEMU sair com código 33 e a série
contiver `Hello from kitty-OS`. O panic handler sai com código 35.

Opções (Fase 2):
- `--features a,b` — features extra do kernel (ex.: `selftest-page-fault`,
  `selftest-double-fault`).
- `--expect-panic` — o teste passa só se o kernel entrar em panic (código
  35 e `KERNEL PANIC` na série).
- `--expect <texto>` — a série tem de conter também `<texto>` (repetível).
  **Usar sempre com os autotestes de falhas**, para verificar a razão.

Textos estáveis na série que os testes podem verificar:
`[cpu] breakpoint at rip=` (prefixo emitido pelo handler de #BP),
`[cpu] breakpoint exception handled, execution resumed`,
`*** CPU EXCEPTION: <nome>`, `=== <nome> (vector N)`,
`non-present page on read in kernel mode`,
`(running on the IST double-fault stack)`,
`[mm] W^X audit: N mappings, 0 writable+executable, 0 user pages in kernel half`,
`[mm] MMIO self-test passed`,
`protection violation on write`, `protection violation on instruction fetch`.

Autotestes de falhas (todos com `--expect-panic`): `selftest-page-fault`,
`selftest-double-fault`, `selftest-stack-overflow` (double fault),
`selftest-write-text` e `selftest-write-idt` (#PF de escrita),
`selftest-exec-data` (#PF de instruction fetch), `selftest-irq-pit` (**sem**
`--expect-panic`: `--expect "hardware IRQ0 (PIT) delivered twice"`; duas
interrupções depois da baseline provam que o EOI funciona),
`selftest-heap-overflow`
(`non-present page on write`). Arranque normal: `[mm] kernel heap ready`,
`heap self-test passed`,
`[irq] interrupts enabled (controller: 8259 PIC); dispatch, IrqSpinLock and port-filter self-tests passed`,
`[acpi] MADT validated` (ou `[acpi] no usable MADT`),
`[apic] capability self-test passed`. Em BIOS (SeaBIOS) o RSDP está na
área 0xE0000–0xFFFFF, que a allow-list de firmware aceita.

`cargo xtask test-memory [--bios] [--release]` corre o arranque normal e
uma compilação separada para cada um dos sete autotestes de falhas. Antes
das falhas, confirma `frame allocator self-test passed`, a auditoria W^X,
`[mm] running on the kernel stack (guard page below it)`, o autoteste do
heap e o do MMIO. Guarda a série em `build/memory-tests/<firmware>-<perfil>/`.
`test` e `test-memory` dão erro se o log não puder ser gravado.

`cargo xtask test-keyboard [--bios] [--release]` verifica a pressão e
libertação de `A` e da seta para cima através de IRQ1. Usa a feature
`selftest-ps2-keyboard` para a emissão dos marcadores de teste e guarda a
série em `build/serial-keyboard.log`.

### Heap do kernel (`alloc`) — ESTÁVEL
Fornece: CLAUDE (`kernel/src/mm/heap.rs`). Usa: todos.
`Box`, `Vec`, `String`, … funcionam depois de `mm::heap::init()`.
Alocações vêm sempre a zeros. O lock do heap é um `IrqSpinLock` (Fase 4),
mas continua a ser **desaconselhado alocar em handlers de interrupção**
(latência imprevisível).

---

### `mm::alloc_frame()` / `mm::PhysFrame` — INSTÁVEL
Fornece: CLAUDE (`kernel/src/mm/pmm.rs`). Usa: núcleo; CODEX (drivers com
DMA, através do VMM quando existir).
```rust
pub fn alloc_frame() -> Option<PhysFrame>;   // frame de 4 KiB, sempre a zeros
impl PhysFrame {
    pub fn addr(&self) -> PhysAddr;
    pub fn share(&self) -> Result<PhysFrame, FrameError>; // +1 referência
}
impl Drop for PhysFrame { /* -1 referência; a 0: limpo e libertado */ }
pub fn pmm::stats() -> PmmStats;              // total/free, sem endereços
```
`PhysFrame` não é `Copy`: cada valor é uma referência. Nunca guardar só o
endereço e deixar o `PhysFrame` cair, senão o frame é libertado.

### `mm::map_mmio` / `MmioRegion` / `CacheType` — INSTÁVEL
Fornece: CLAUDE (`kernel/src/mm/vmm.rs`). Usa: CODEX (drivers).
```rust
pub enum CacheType { WriteBack, WriteCombining, Uncached }
pub unsafe fn mm::vmm::map_mmio(phys: PhysAddr, len: u64, cache: CacheType)
    -> Result<MmioRegion, MapError>;
impl MmioRegion {
    pub fn read<T: MmioValue>(&self, offset: u64) -> Option<T>;   // u8/u16/u32/u64
    pub fn write<T: MmioValue>(&self, offset: u64, v: T) -> Option<()>;
    pub fn len(&self) -> u64;
}
```
Mapeia numa janela própria, nunca executável; recusa RAM/firmware. Acessos
voláteis, com limites e alinhamento verificados (`None` se inválidos).
Contrato de `map_mmio` (unsafe): nenhum acesso ao dispositivo pode violar a
segurança de memória (ex.: DMA). Para registos de dispositivos use
`CacheType::Uncached`; para framebuffers `WriteCombining`.

### `mm::MapFlags` / `mm::vmm::with_kernel_space` — INSTÁVEL
Fornece: CLAUDE. Uso interno do núcleo (pilhas de threads, heap).
`MapFlags { writable, executable, user, global, cache }`; W+X é recusado.

### Interrupções (Fase 4) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/arch/x86_64/irq.rs`, reexportado como
`arch::irq`). Usa: CODEX (drivers). Responde à issue #13.

**Registar um IRQ de uma linha ISA** (ex.: teclado PS/2 = linha 1):
```rust
pub type IrqHandler = fn(Vector);
pub fn arch::irq::register_isa(line: u8, handler: IrqHandler) -> Result<Vector, IrqError>;
pub fn arch::irq::unregister_isa(line: u8) -> Result<(), IrqError>;
```
- O núcleo escolhe um vetor livre, pede ao controlador ativo para ligar a
  linha a esse vetor (o PIC usa sempre `0x20 + linha`, por isso o IRQ1 chega
  no vetor **0x21**; o I/O APIC poderá usar outro), instala o handler e **só
  depois** desmascara a linha.
- `IrqError`: `InvalidLine`, `InUse`, `NoFreeVector`, `ControllerError`,
  `NotInitialised`.

**Contexto em que o handler corre:**
- ring 0, na pilha atual do kernel, com **interrupções desligadas** (os
  handlers nunca se aninham);
- curto, sem bloquear nem dormir;
- pode usar `IrqSpinLock` (todos os globais do kernel usam); nunca um
  `SpinLock` simples que código fora de interrupções também use;
- não deve alocar (é seguro, mas torna a latência imprevisível);
- **não envia EOI**: o núcleo envia-o depois de o handler voltar, para todo o
  interrupt não espúrio num vetor 0x20–0xEF, haja ou não handler. IRQs
  espúrios (IRQ7/IRQ15 do PIC, vetor 0xFF do APIC) nunca chegam ao handler.
- `connect_isa` de um controlador só pode devolver vetores 0x20–0xEF
  (senão `ControllerError`).
- **Desde a 9b (vários CPUs):**
  - os vetores 0xF1 e 0xF2 são IPIs do núcleo (`register_internal` recusa-os);
  - **nenhum código pode ficar à espera ativa com interrupções desligadas fora de um spinlock** durante mais do que uns milissegundos: os outros CPUs esperam pela resposta dele ao TLB shootdown, e ao fim de alguns segundos o kernel entra em pânico. Esperar num `SpinLock`/`IrqSpinLock` está bem, porque a espera atende os pedidos.
- **Desde a 9c (threads em todos os CPUs, D-071):**
  - o vetor 0xF3 também é do núcleo (reschedule);
  - **uma thread pode mudar de CPU** em qualquer preempção. Um driver não pode assumir que corre no CPU 0, nem guardar "o CPU atual" e usá-lo depois com interrupções ligadas;
  - os handlers de IRQs de dispositivos continuam a correr só no BSP (os APs têm TPR = 0xE0). Uma thread de um driver **não** deve mexer no LAPIC local (timer, EOI) fora do handler: pode estar noutro CPU;
  - o `tick()` do scheduler só pode ser chamado pelo handler do timer do BSP; o núcleo passa-o aos outros CPUs.

**Fontes locais do APIC (issue #36):**
```rust
pub fn arch::irq::register_local(handler: IrqHandler) -> Result<Vector, IrqError>;
pub fn arch::irq::unregister_local(vector: Vector) -> Result<(), IrqError>;
```
- Reserva um vetor de dispositivo livre (0x30–0xEF) e instala o handler,
  **sem** rota ISA (timer, erro ou térmica da LVT do local APIC).
- Ordem: programar a LVT **mascarada** com o vetor devolvido → só depois
  desmascarar. Para parar ou reconfigurar: **mascarar primeiro**, depois
  `unregister_local`. Uma interrupção já a caminho que chegue depois
  encontra o vetor sem handler: conta como inesperada e **recebe na mesma o
  EOI** (regra de EOI por origem, D-039), por isso o APIC nunca fica preso.
- O EOI é do núcleo, como para todas as fontes de dispositivo. É sempre
  uma escrita no EOI do local APIC, também com o PIC ativo: com o PIC, um
  vetor 0x30–0xEF só pode vir do local APIC (9d-3a), e um EOI no PIC
  terminaria outra interrupção qualquer.
- O MSI das funções PCI (`PciFunction::enable_msi`) usa esta função por
  dentro; os drivers PCI não a chamam diretamente.
- Pode ser chamado antes ou depois do `sti`. Só o CPU de arranque nesta
  fase (o timer local é por CPU: com SMP, Fase 9, cada CPU regista o seu).

**Controlador de interrupções** (para o driver de I/O APIC + local APIC):
```rust
pub trait InterruptController: Sync {
    fn name(&self) -> &'static str;
    fn connect_isa(&self, line: u8, preferred: Vector) -> Result<Vector, IrqError>; // deixa mascarada
    fn unmask_isa(&self, line: u8);
    fn mask_isa(&self, line: u8);
    fn eoi(&self, vector: Vector);
    fn is_spurious(&self, vector: Vector) -> bool;
    fn disable(&self);
}
pub fn arch::irq::set_controller(c: &'static dyn InterruptController);
```
Até haver driver de APIC, o controlador é o PIC 8259 do núcleo (D-039).
`set_controller` mascara o anterior e esquece as linhas ligadas por ele (os
drivers registam-se de novo). Os métodos são chamados com interrupções
desligadas e o lock da tabela preso: não podem chamar de volta `arch::irq`.

**Mapa de vetores:** 0x00–0x1F exceções · 0x20–0x2F PIC · 0x30–0xEF
dinâmicos · 0xF0–0xFE internos do kernel · 0xFF espúrio do APIC.

**Acesso a hardware sem `unsafe`** (crate `kitty-hal`, D-038):

`&R` implementa `RegisterBlock` quando `R` o implementa, incluindo traits
dinâmicos. Todas as larguras são delegadas com os mesmos limites e resultados;
a referência não alarga as permissões da concessão.

```rust
pub trait kitty_hal::PortBlock {            // portas I/O, por offset da base
    fn read8(&self, offset: u16) -> Option<u8>;
    fn write8(&self, offset: u16, value: u8) -> Option<()>;
}
pub trait kitty_hal::RegisterBlock {
    // Valores inteiros, por offset em bytes, com alinhamento natural.
    fn read8(&self, offset: u64) -> Option<u8>;
    fn write8(&self, offset: u64, value: u8) -> Option<()>;
    fn read16(&self, offset: u64) -> Option<u16>;
    fn write16(&self, offset: u64, value: u16) -> Option<()>;
    // Também read32/write32/read64/write64.
}
pub fn arch::legacy::claim(d: LegacyDevice) -> Option<LegacyPorts>; // impl PortBlock
// LegacyDevice::I8042 → offsets 0 (0x60, dados) e 4 (0x64, estado/comando)
// LegacyDevice::Pit   → offsets 0–3 (0x40–0x43) · LegacyDevice::Cmos → 0–1
// LegacyDevice::Com2  → offsets 0–7 (0x2F8–0x2FF), IRQ ISA 3 (#72, D-061)
```
Os acessos de 8 e 16 bits têm implementações por omissão que devolvem
`None`. As concessões APIC continuam limitadas a 32 bits. O
`MmioRegion` permite as quatro larguras, com limites e alinhamento
verificados. Um acesso estreito toca apenas no registo pedido.

Cada dispositivo só pode ser reclamado uma vez (o `Drop` liberta-o). Offsets
fora da lista devolvem `None`. **Escritas filtradas:** na porta de comando do
i8042 (offset 4) só passam `0x20, 0x60, 0xA7, 0xA8, 0xA9, 0xAA, 0xAB, 0xAD,
0xAE, 0xD4` (`I8042_ALLOWED_COMMANDS`); `0xD1` (output port: reset/A20) e
`0xF0`–`0xFF` (pulsos/reset) devolvem `None`. No CMOS, o bit 7 do índice
(desliga NMIs) é sempre escrito a 0. Se um driver precisar de outro comando,
pede-o numa issue `para-claude`.

**ACPI e APIC (issue #18):**

`kitty_acpi::madt::Madt::local_processors()` devolve os registos Local APIC
xAPIC ativos, pela ordem do firmware. Cada registo tem `apic_id` e
`acpi_uid`. O parser rejeita identificadores ativos duplicados, e o
iterador ignora processadores desativados ou que só podem ser ativados
mais tarde. A opção de compilação `smp-discovery` usa a cópia validada
da MADT e indica a contagem anunciada pelo firmware no arranque. O
diagnóstico de CPUs online da Fase 9a indica quantos arrancaram.
Se a MADT não estiver disponível, o diagnóstico de descoberta
indica que a topologia está indisponível.

```rust
pub struct devices::Platform<'a> {
    pub madt: Option<&'a [u8]>,   // cópia da MADT, validada sobre a própria cópia
}                                 // (assinatura, tamanho ≤ 64 KiB, checksum)
pub fn devices::init(platform: &Platform<'_>);

pub fn arch::apic::local_apic() -> Result<LocalApicRegisters, ApicError>;
pub fn arch::apic::io_apic(phys: u64) -> Result<IoApicRegisters, ApicError>;
// ambos: impl kitty_hal::RegisterBlock (32 bits; outras larguras → None)
// ApicError: Disabled, X2Apic, NotDeclared, Implausible, InUse, MapFailed
```
- **Local APIC:** a base vem do MSR IA32_APIC_BASE. Se o APIC estiver
  desligado ou em **x2APIC**, devolve erro: ficar no PIC. Escrevíveis: TPR
  0x080, EOI 0x0B0, SVR 0x0F0 (vetor espúrio tem de ser **0xFF**), LVT
  timer 0x320 e erro 0x370 (só Fixed), LINT0 0x350 e LINT1 0x360 (Fixed,
  NMI ou ExtINT), contagem inicial 0x380, divisor 0x3E0. O **ICR**
  (0x300/0x310) **não** é escrevível (IPIs são do núcleo). Leitura: qualquer
  registo alinhado < 0x400.
- **I/O APIC:** `phys` tem de ser um dos endereços que a MADT validada pelo
  kernel declara (entrada tipo 1), sem sobrepor a página do local APIC nem
  outro I/O APIC, e com versão plausível; janela de 0x20 bytes: IOREGSEL
  (0x00) e IOWIN (0x10). **Ao reclamar, o IOREGSEL fica em 0x01 (versão).**
  O kernel serializa seletor e janela internamente (os filtros não dependem
  disso), mas uma sequência "seleciona, lê, modifica, escreve" do driver
  continua a precisar do lock do próprio driver para ser coerente.
  Redireções permitidas: Fixed, Lowest-priority, NMI, ExtINT.
- **Vetores:** uma LVT ou redireção Fixed/Lowest-priority **não mascarada**
  tem de usar um vetor **0x20–0xEF**. Mascarada, o vetor não é verificado
  (é-o quando for desmascarada, porque cada escrita leva o registo inteiro).
- Cada APIC tem um só dono de cada vez; o `Drop` liberta-o.
- **Não usar as capacidades no handler de NMI**: usam `IrqSpinLock` e o
  `cli` não mascara NMIs (deadlock se a NMI chegar com o lock preso).

`kitty_acpi::madt::Madt::local_x2apic_processors()` lê os registos
Processor Local x2APIC de tipo 9. Devolve os processadores ativos pela
ordem do firmware, com o ID x2APIC e o UID ACPI de 32 bits. A consulta
recusa IDs ou UIDs ativos repetidos entre esses registos. A validação
de forma e dos campos reservados ocorre ao analisar a tabela. A consulta
serve a descoberta de topologia. Usar x2APIC para interrupções ou para
arrancar processadores requer uma interface própria do núcleo.
[ACPI 6.5, secção 5.2.12.12](https://uefi.org/specs/ACPI/6.5/05_ACPI_Software_Programming_Model.html#processor-local-x2apic-structure)

**Transição PIC → APIC** (em `devices::init`, com interrupções desligadas):
1. Estado à entrada: PIC remapeado e com **todas** as linhas mascaradas;
   MADT validada; endereços dos I/O APIC registados no kernel.
2. Sem `platform.madt`, ou `local_apic()` com erro (`X2Apic`, `Disabled`):
   **ficar no PIC** (não fazer nada).
3. Driver de APIC: `io_apic(addr)` para cada I/O APIC da MADT →
   `mask_all()` (apaga as rotas do firmware) → local APIC: SVR com software
   enable e vetor espúrio **0xFF**, TPR = 0, LVT timer/erro **mascarados**,
   LINT0 **mascarado** (o ExtINT do PIC deixa de ser usado), LINT1 = **NMI**
   segundo as entradas "Local APIC NMI" da MADT (a configuração de NMI é
   separada do encaminhamento de IRQs).
4. `arch::irq::set_controller(&APIC)`: o núcleo mascara o PIC por completo
   e esquece as linhas ligadas por ele.
5. Só depois os outros drivers fazem `register_isa`: `connect_isa` aplica os
   overrides da MADT (ex.: no QEMU q35 o IRQ0 vai para a GSI 2), deixa a rota
   **mascarada**, o núcleo instala o handler e só então desmascara.
6. O kernel liga as interrupções (`sti`) depois de `devices::init`.
O EOI do APIC é a escrita em 0x0B0 feita por `InterruptController::eoi`.

**initrd (issue #22):**
```rust
pub struct devices::Platform<'a> {
    pub madt: Option<&'a [u8]>,
    pub initrd: Option<&'static [u8]>,   // módulo `kitty-initrd`, validado
}
```
- **Marca:** `module_string: kitty-initrd` no `limine.conf` (chega no campo
  `cmdline` do ficheiro). Comparação **exata** (`kitty-initrdX` não conta).
- **Validação do núcleo** antes de criar o slice: um só módulo marcado
  (dois → recusado como ambíguo; mais de 64 módulos → recusado); tamanho
  1 B–128 MiB; o intervalo físico inteiro dentro de uma única região "kernel
  and modules" do mapa, sem tocar em nenhuma página da imagem do kernel, e
  com todas as páginas mapeadas só de leitura.
- **Garantias do slice:** imutável e válido para sempre (`'static`): as
  páginas estão mapeadas só de leitura e NX no HHDM e o PMM nunca as entrega.
  Não há cópia: o VFS pode guardar referências para os ficheiros do arquivo.
  O slice tem exatamente o tamanho do ficheiro reportado pelo Limine.
- **Falhas:** sem módulo → `None` e `[initrd] no module`; módulo recusado →
  `None` e `[initrd] module REFUSED (<razão>)` (`Ambiguous`,
  `TooManyModules`, `BadSize`, `NotInDirectMap`, `OutsideModuleMemory`,
  `OverlapsKernel`, `WritableAlias`). O arranque continua sem initrd.
- **O que fica com o VFS (Codex):** validar o formato USTAR (cabeçalhos,
  checksums, tamanhos, nomes) antes de expor qualquer entrada.
- Marcadores na série: `[initrd] module validated (N KiB, read-only)`,
  `[initrd] no module`, `[initrd] module REFUSED`.

**Onde ligar um driver:** em `kernel::devices::init()`
(`kernel/src/devices/`), que corre depois do heap e do núcleo de
interrupções e **antes** de as interrupções serem ligadas (D-040). Ex. para
o teclado:
```rust
// kernel/src/devices/keyboard.rs (Rust seguro; o lint proíbe unsafe aqui)
static KBD: IrqSpinLock<Option<kitty_ps2::I8042<LegacyPorts>>> = IrqSpinLock::new(None);
fn on_irq1(_: Vector) { if let Some(k) = KBD.lock().as_mut() { k.on_interrupt(); } }
pub fn init() {
    let Some(ports) = legacy::claim(LegacyDevice::I8042) else { return };
    // … configurar o i8042 (Set 2, sem tradução) …
    *KBD.lock() = Some(kitty_ps2::I8042::new(ports));
    let _ = irq::register_isa(1, on_irq1);
}
```

### Configuração PCI, só leitura (`arch::x86_64::pci`) — INSTÁVEL
Fornece: CLAUDE (issue #70, D-061). Usa: CODEX (`kernel/src/devices`, que entrega a cópia ao parser `kitty-pci`).
```rust
pub fn PciAddress::new(bus: u8, device: u8, function: u8) -> Result<PciAddress, ConfigError>; // device < 32, function < 8
pub fn read_config(addr: PciAddress, dst: &mut [u8]) -> Result<(), ConfigError>; // dst.len() = 64 ou 256
pub const HEADER_LEN: usize = 64;          // cabeçalho
pub const CONVENTIONAL_LEN: usize = 256;   // cabeçalho + listas de capacidades
// ConfigError::OutOfRange  → número de dispositivo/função ou comprimento inválido
// ConfigError::Absent      → não há função nesse endereço (vendor = 0xFFFF)
// ConfigError::Unavailable → a máquina não tem o mecanismo #1 (0xCF8/0xCFC)
```
- **Âmbito:** segmento 0, barramentos 0–255, só o espaço convencional (256 B). O ECAM/MCFG (espaço estendido) vem num contrato posterior.
- **Exclusão mútua:** o núcleo é o único dono das portas 0xCF8/0xCFC. Cada `read_config` faz a seleção e as leituras sob um único `IrqSpinLock`, por isso a cópia é consistente e nunca se mistura com outro leitor.
- **Só leitura:** não há escrita de configuração. Escrever pode mover BARs para cima da RAM ou ligar o bus mastering (DMA); isso fica para o contrato de atribuição de recursos.
- **Enumeração:** percorrer barramento/dispositivo/função.
  - O header type está no offset 0x0E. Só se sondam as funções 1–7 se o bit 7 do header type da função 0 estiver ligado (alguns dispositivos antigos repetem a função 0 nas outras).
  - `Absent` não é um erro, é "não há nada aqui".
  - Com o CRS Software Visibility de PCIe ligado (não está por omissão), o vendor pode aparecer como 0x0001; nesse caso a função está a arrancar e não deve ser usada.
- **Custo:** um `read_config` de 256 B faz ~130 acessos a portas com as interrupções desligadas (~100–200 µs em hardware real). Serve para a enumeração; não é para leituras frequentes.
- **Marcadores de arranque:**
  - um arranque normal **só deteta** e nunca para por causa do hardware. Escreve `[pci] read-only configuration access ready (host bridge vendor 0x....)`, ou `[pci] configuration mechanism #1 present, no device at 00:00.0`, ou `[pci] no configuration mechanism #1 on this machine`;
  - as verificações de entrada (números e comprimentos inválidos recusados) correm sempre, porque não dependem do hardware;
  - a feature `selftest-pci-topology` (só para a matriz do QEMU) verifica também que o host bridge responde e que 255:31.7 está vazio, e escreve `[pci] topology self-test passed (...)`. Isto é uma propriedade do QEMU, não do contrato (revisão do #92).
- **Descoberta:** `kitty_pci::enumerate(read, visit)` lê cabeçalhos de 64 B,
  começando no barramento 0 do segmento 0. Segue pontes PCI-PCI com
  numeração coerente, visita cada barramento uma vez e ignora CRS.
  O visitante recebe o endereço PCI e o cabeçalho descodificado.
  O núcleo reporta o número de funções. Com `selftest-pci-enumeration`
  reporta também os endereços PCI e as classes.
- **Virtio-blk:** `Header::is_virtio_block()` identifica o dispositivo.
  `ConfigSpace::virtio_block_layout()` usa a cópia de 256 B para
  localizar as regiões comuns, de notificação, ISR e de configuração
  do dispositivo. Exige uma capacidade válida de cada tipo e fornece
  o multiplicador de notificações. Os deslocamentos das regiões de
  configuração comum e específica do dispositivo têm alinhamento de
  4 bytes. Para notificações de 16 bits, a região tem alinhamento de
  2 bytes e o multiplicador pode ser zero ou uma potência de dois a
  partir de 2. O ISR ocupa um byte. Antes de aceder aos registos, o
  controlador deve chamar `validate_bar_lengths` com os comprimentos
  das concessões de memória para essa função PCI. Um BAR ausente ou de
  I/O corresponde a `None`. `queue_notify_bar_offset` calcula o
  deslocamento alinhado de 16 bits dentro da região de notificação,
  para o modo sem `VIRTIO_F_NOTIFICATION_DATA`.
  Com `selftest-virtio-blk-pci`, o núcleo reporta o ID PCI e anuncia
  a configuração moderna apenas quando encontra as capacidades
  obrigatórias. A CI exercita os modos moderno e legado do QEMU.
  [Virtio 1.2, secção 4.1.4](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html)
- **Registos comuns do virtio-blk:** depois de validar os BAR e mapear
  o BAR indicado por `layout.common.bar`, o driver chama
  `layout.common_config(&registers)`. Obtém `VirtioBlockCommon` com
  `status` (8 bits), `num_queues` e `msix_config` (16 bits).
  A feature `selftest-virtio-blk-mmio` reclama a função, valida as
  regiões e confirma estes acessos. Mantém bus mastering desligado.
  A série regista `[pci] virtio-blk common MMIO verified:`.
  `layout.negotiate_read_only(&registers, reset_polls)` faz um reset
  com espera limitada, confirma VERSION_1 e negoceia só esse bit e RO
  quando anunciado. Confirma FEATURES_OK e devolve os bits aceites.
  O chamador conserva bus mastering desligado. DRIVER_OK só será
  ativado depois de instalar a fila DMA. Em erro, o método tenta
  marcar FAILED no registo de estado.
- **Leituras por DMA do virtio-blk:** `layout.read_capacity(common, device,
  polls)` lê os dois registos de 32 bits da capacidade em sectores de
  512 bytes e só aceita o valor quando a geração da configuração não
  muda. Recusa regiões curtas ou desalinhadas e tem tentativas limitadas.
  `VirtioBlockQueue::new(&mut dma, capacity)` prepara uma fila dividida
  de oito entradas numa concessão `DmaMemory` contígua, alinhada a
  16 bytes e com pelo menos 753 bytes. O chamador conserva a posse
  dessa memória. É o alias emprestado de `OwnedVirtioBlockQueue<&mut M>`.
  Para conservar a fila num controlador, usar
  `OwnedVirtioBlockQueue::from_dma(dma, capacity)`: a fila recebe a
  concessão por valor e devolve `(dma, erro)` se a inicialização falhar.
  `into_dma` recupera a concessão para o teardown; não pára o dispositivo
  nem autoriza libertar ou reutilizar memória com DMA ainda ativa.
  O núcleo confirma reset e bus mastering desligado antes de `free_dma`,
  também quando a construção da fila é recusada por capacidade zero.
  Há apenas um pedido de leitura pendente, com três
  descritores fixos: cabeçalho, dados e estado. Não envia escritas.
  `configure(common, &layout)` exige FEATURES_OK sem DRIVER_OK e devolve
  queue_notify_off. O chamador usa `queue_notify_bar_offset`, ativa
  bus mastering e só depois DRIVER_OK. `read_sector` valida o LBA,
  publica o pedido com barreiras e espera com limite. Valida o índice
  usado, o identificador, o comprimento e o estado antes de copiar
  dados para a saída. Em erro, a saída fica intacta; um erro após a
  publicação inutiliza a fila para impedir reutilização de DMA pendente.
  Antes de libertar a concessão, incluindo em erro, o chamador tem de
  confirmar reset do dispositivo e desligar bus mastering. A feature
  `selftest-virtio-blk-read` verifica doze sectores sintéticos no QEMU,
  reutiliza o anel e confirma a libertação após reset. A inicialização
  normal ainda não monta um sistema de ficheiros por este controlador.
- **Fila dividida do virtio-blk:** `VirtioSplitQueueLayout::new(queue_size)`
  calcula o comprimento e o alinhamento em bytes da tabela de
  descritores e dos anéis disponível e usado. O tamanho selecionado
  tem de ser uma potência de dois entre 1 e 32 768. Os anéis reservam
  espaço para os campos de índice de eventos. Cada área tem o seu
  próprio endereço e precisa de memória fisicamente contígua quando
  o núcleo conceder DMA. O dispositivo lê os descritores e o anel
  disponível e escreve no anel usado.
  [Virtio 1.2, secção 2.7](https://docs.oasis-open.org/virtio/virtio/v1.2/virtio-v1.2.html)

### Controlador virtio-blk persistente (`devices::virtio_block`) — INSTÁVEL

Fornece: CODEX. A feature opt-in `virtio-block` instala o primeiro
endpoint moderno com configuração válida. Conserva a função PCI, os
BAR e a fila com posse DMA entre chamadas; não envia escritas e usa
polling limitado. O caminho de arranque sem a feature mantém a enumeração
anterior, e um dispositivo apenas legado não é reclamado por este driver.

```rust
pub fn disk() -> Option<Disk>;
pub fn shutdown() -> Result<(), Error>;
// Disk: Clone + Copy; impl kitty_storage::ReadSectors, sectores de 512 bytes.
```

`Disk` conserva a identidade da função e a capacidade observada. Valida
pedidos inteiros e a soma LBA + contagem antes de I/O. As submissões são
serializadas por `IrqSpinLock`, uma por sector; o guard é largado entre
sectores para restaurar interrupções. Uma falha de transporte inutiliza
a fila, impedindo novas submissões até ao encerramento. O dispositivo e
os dados têm de permanecer estáveis durante a utilização da vista.

`shutdown` retira o controlador publicado, confirma reset, desativa bus
mastering e só depois liberta a concessão DMA. Os tokens antigos deixam
de permitir I/O e nunca passam a representar silenciosamente outra
função PCI. Se não for possível confirmar a paragem, a memória não é
reutilizada pelo alocador. A identidade PCI continua reclamada para o
resto do boot, conforme o contrato do núcleo. O token é para código
confiável do kernel; capacidades e direitos de processos são verificados
na camada de handles. Esta feature ainda não instala um mount VFS.

`selftest-virtio-persistent` conserva o controlador até depois dos testes
de processos e SMP. Lê o ficheiro GPT/FAT32 repetidamente, cria dois
leitores, verifica limites sem modificar o destino e confirma que um
token antigo falha após shutdown. A série identifica os dois leitores e
`[storage] persistent virtio GPT/FAT32 verified after process self-tests`.
A CI release exercita GPT principal e de reserva com quatro CPUs nos
dois firmwares, e uma GPT inválida após a qual o teardown continua a ser
obrigatório.

### Posse de funções PCI e BAR (`arch::x86_64::pci::claim`) — INSTÁVEL
Fornece: CLAUDE (issue #70, D-072). Usa: CODEX (drivers de dispositivos PCI, por exemplo o virtio-blk).
```rust
pub fn claim(addr: PciAddress) -> Result<PciFunction, ClaimError>;
impl PciFunction {
    pub fn address(&self) -> PciAddress;
    pub fn class(&self) -> (u8, u8, u8);          // classe, subclasse, prog-if
    pub fn bar(&self, index: usize) -> Bar;       // Bar::None | Io { base, len } | Memory { base, len, prefetchable }
    pub fn map_bar(&mut self, index: usize) -> Result<MmioRegion, BarError>; // uma vez por BAR; liga o decode de memória
    // 9d-2 (claim::dma)
    pub fn alloc_dma(&mut self, len: u64, reach: DmaReach) -> Result<DmaBuffer, DmaError>;
    pub fn enable_bus_master(&mut self) -> Result<(), DmaError>;
    pub fn disable_bus_master(&mut self) -> Result<(), DmaError>;   // lido de volta + PCIe sem transações pendentes
    pub fn bus_master_enabled(&self) -> Result<bool, DmaError>;
    pub fn free_dma(&mut self, buffer: DmaBuffer) -> Result<(), (DmaBuffer, DmaError)>;
    // 9d-3a (claim::msi)
    pub fn enable_msi(&mut self, handler: IrqHandler) -> Result<Vector, MsiError>;
    pub fn disable_msi(&mut self) -> Result<(), MsiError>;   // lido de volta; só então liberta o vetor
    pub fn msi_enabled(&self) -> Result<bool, MsiError>;
    // 9d-3b (claim::msix)
    pub fn msix_entries(&self) -> Option<u16>;                // tamanho da tabela, se houver MSI-X
    pub fn enable_msix(&mut self, entry: u16, handler: IrqHandler) -> Result<Vector, MsiError>;
    pub fn disable_msix_entry(&mut self, entry: u16) -> Result<(), MsiError>; // máscara lida de volta; só então liberta o vetor
    pub fn disable_msix(&mut self) -> Result<(), MsiError>;   // MSI-X desligado e lido de volta; liberta todos os vetores
    pub fn msix_enabled(&self) -> Result<bool, MsiError>;
}
impl kitty_hal::DmaMemory for DmaBuffer { /* len, device_address, read8..64(&self), write8..64(&mut self) */ }
// ClaimError: Config(ConfigError) | NotClaimable | AlreadyClaimed | TooMany
// BarError:   NoSuchBar | NotMemory | Invalid | Protected | Interrupts | AlreadyMapped | NoRoom
// DmaReach:   Below4G | Anywhere
// DmaError:   BadLength | NoMemory | Quota | BusMasterOn | Busy | WrongOwner | Retired | Config
// MsiError:   NoCapability | NoLocalApic | NoVector | AlreadyEnabled | NotEnabled | Config | NoEntry | TooMany | Table | BusMasterOn
```
- **Posse:** uma função tem um só dono até ao fim do arranque. Não se reclamam pontes, controladores de ecrã nem periféricos de sistema (classes 03, 06 e 08).
- **Bus mastering:** fica **desligado** desde o `claim`. Só o dono o liga, com `enable_bus_master`. O `map_bar` não lhe mexe. Largar a `PciFunction` desliga-o.
- **DMA (9d-2):**
  - `alloc_dma` dá páginas contíguas a zeros, arredondadas a 4 KiB: no máximo 256 KiB por buffer e 4 MiB vivos no núcleo inteiro. `Below4G` para dispositivos de 32 bits.
  - `&mut M` implementa `DmaMemory` quando `M` o implementa, delegando
    todos os acessos na mesma concessão. O empréstimo conserva limites,
    alinhamento, endereço e exclusividade de escrita.
  - O driver só usa o trait `kitty_hal::DmaMemory`: acessos voláteis, alinhados e com limites; `None` se estiverem fora. `device_address(offset)` dá o endereço para os descritores: é **físico**, só pode aparecer na série.
  - **Antes de ligar:** parar todos os motores que o firmware possa ter deixado ligados. O bus mastering vale para a função inteira.
  - **Ordem para libertar:** parar o dispositivo, `disable_bus_master()`, depois `free_dma(buffer)`. Com o bus mastering ligado, o `free_dma` devolve `Err((buffer, BusMasterOn))`.
  - **Só no fim:** depois do primeiro `free_dma` bem-sucedido, o `enable_bus_master` devolve `Retired` para sempre. Enquanto o dispositivo trabalha, os buffers reutilizam-se, não se libertam.
  - Um `DmaBuffer` largado sem `free_dma` fica perdido de propósito: nunca volta ao PMM.
  - Ordem com o dispositivo: as escritas no buffer são voláteis e o x86 não as reordena com a escrita seguinte num registo (UC), como a campainha de uma fila. Não é preciso `fence` no x86. Ainda assim, um driver portável usa `core::sync::atomic::fence(Release)` antes da campainha.
- **Interrupções MSI (9d-3a):**
  - O `claim` desliga o MSI e o MSI-X, deixe o firmware o que deixar. Uma lista de capacidades malformada faz o `claim` devolver `NotClaimable`.
  - `enable_msi(handler)`: o **núcleo** escolhe o vetor (0x30–0xEF) e compõe a mensagem. O destino é sempre o CPU de arranque, em modo físico, entrega fixa, por flanco. Só um vetor por função. Liga também o bit INTx Disable do registo de comando.
  - Uma MSI é uma escrita do dispositivo na memória, por isso **só chega com o bus mastering ligado**.
  - O handler segue as regras de `irq` (curto, sem bloquear; o EOI é do núcleo). Tem de confirmar no estado do dispositivo se há trabalho: pode ser chamado uma vez sem nada para fazer, por uma mensagem atrasada de um dono anterior do vetor.
  - `disable_msi()` só liberta o vetor depois de ler o MSI como desligado. Largar a `PciFunction` desliga-o.
  - Se o MSI ou o MSI-X não desligarem (no `claim` ou depois de um `enable_msi`/`enable_msix` falhado), o bus mastering é desligado logo e `enable_bus_master`, `enable_msi` e `enable_msix` devolvem `Config` para sempre.
  - `NoLocalApic` em máquinas em modo x2APIC, em que o CPU de arranque não serve IPIs, ou em que o seu APIC ID não cabe numa mensagem (> 0xFE). Ainda não há INTx.
- **Interrupções MSI-X (9d-3b):**
  - A capability tem de ocupar doze bytes completos no espaço PCI convencional. Offsets truncados/desalinhados são recusados com `NotClaimable` durante a leitura inicial, antes de reservar a função ou escrever na configuração. Os três offsets usam aritmética verificada.
  - Os BAR com a tabela MSI-X ou o PBA **nunca** vão para o driver: o `map_bar` devolve `Interrupts`. No virtio-pci do QEMU a tabela está no BAR 1 e os registos virtio no BAR 4, por isso o driver não perde nada. Uma função com a tabela no mesmo BAR dos registos (comum no NVMe) ainda não se pode usar.
  - `enable_msix(entry, handler)`: o driver escolhe a entrada (`entry < msix_entries()`) e o **núcleo** escolhe o vetor e compõe a mensagem, como no MSI. O primeiro `enable_msix` liga o MSI-X com todas as entradas mascaradas e liga o INTx Disable, e exige o bus mastering **desligado** (`BusMasterOn`): a ordem é `enable_msix` → configurar o dispositivo → `enable_bus_master`. No máximo 4 entradas ativas por função (`TooMany`).
  - Se a tabela ou o PBA não estiverem num BAR de memória válido, **todos** os BAR da função são recusados (`Interrupts`). Uma função com dois BAR de memória sobrepostos é recusada (`Protected`).
  - Depois, o driver diz ao dispositivo que entrada usa cada fonte. No virtio: `queue_msix_vector` de cada fila e `config_msix_vector`, no common config. Deve ler o valor de volta: o dispositivo escreve 0xFFFF (`NO_VECTOR`) se recusar. Um reset do dispositivo virtio repõe 0xFFFF.
  - Só chega com o bus mastering ligado, e só se o anel não pedir para suprimir as interrupções (no virtio, a flag `VIRTQ_AVAIL_F_NO_INTERRUPT` do anel disponível tem de estar a 0).
  - O handler segue as mesmas regras do MSI: curto, e confirma no dispositivo se há trabalho.
  - `disable_msix_entry(entry)` mascara uma entrada. `disable_msix()` desliga o MSI-X e liberta todos os vetores. Largar a `PciFunction` também o desliga.
  - O MSI e o MSI-X nunca estão ligados ao mesmo tempo (`AlreadyEnabled`). `Table` quando a tabela não cabe num BAR de memória válido.
- **Decode:** o `claim` também desliga o decode de memória e de I/O. O de memória só volta com o primeiro `map_bar` bem-sucedido. Antes disso o dispositivo não responde nos seus BAR.
- **BAR:** o tamanho é medido no `claim` (o driver lê-o com `bar(i)`). `map_bar` só aceita BAR de memória tal como o firmware os pôs; as recusas estão em D-072. Como o decode de memória liga todos os BAR da função, o `map_bar` recusa (`Protected`) se **qualquer** BAR de memória da função for inválido, mesmo que não seja o pedido. A `MmioRegion` está limitada ao tamanho do BAR: os acessos fora do intervalo ou desalinhados devolvem `None`.
- **Endereços físicos:** `bar(i)` devolve bases físicas. Os drivers não as podem mostrar no ecrã (só na série).
- **Ainda não há:** BAR de I/O, INTx nem escritas de configuração para drivers.
- **Marcadores:**
  - a validação das regras dos BAR (sem hardware) e a recusa do host bridge correm em cada arranque, dentro do autoteste de validação PCI;
  - a feature `selftest-pci-claim` (só QEMU q35) reclama o AHCI em 00:1f.2, recusa um segundo `claim`, recusa o BAR de I/O, mapeia o ABAR uma vez e lê o registo de versão. Escreve na série `[pci] claim self-test passed: AHCI claimed once, I/O BAR refused, ABAR N bytes mapped once, version 0x...`;
  - a mesma feature envia depois um IDENTIFY por DMA ao primeiro porto AHCI com um dispositivo e escreve `[pci] DMA self-test passed: IDENTIFY written by the device on AHCI port N, page not freeable with bus mastering on, freed once off, then retired`;
  - com a mesma feature, o IDENTIFY acaba numa interrupção MSI verdadeira, e o EOI no local APIC é confirmado pelo registo ISR. Escreve `[pci] MSI self-test passed: IDENTIFY completion delivered as MSI on vector 0x.., MSI off and vector released`;
  - a feature `selftest-pci-msix` (QEMU com `--disk`) recusa ao driver o BAR da tabela do virtio-blk e faz uma leitura de um sector acabar numa interrupção MSI-X verdadeira. Escreve `[pci] MSI-X self-test passed: table BAR kept back, virtio-blk read completed as MSI-X on vector 0x.., entry masked, MSI-X off and vectors released`;
  - as regras dos buffers de DMA, a composição das mensagens MSI e a posição da tabela MSI-X correm em cada arranque, dentro do autoteste de validação PCI.

### UART para drivers: COM2 (`LegacyDevice::Com2`) — INSTÁVEL
Fornece: CLAUDE (issue #72, D-061). Usa: CODEX (`kitty-uart`).
- O driver reclama `legacy::claim(LegacyDevice::Com2)`, que dá um `PortBlock` com os offsets 0–7 a partir de 0x2F8, e regista a IRQ com `arch::irq::register_isa(3, handler)`.
  - Não há filtro de valores: os registos só afetam a UART, as linhas de modem e a IRQ.
  - Qualquer DMA de UARTs Super I/O precisaria do 8237, e o **8237 nunca pode ser reclamado** (é um invariante de `legacy`).
- **Testar a presença é obrigatório:** sem um segundo `-serial` no QEMU, ou sem COM2 no hardware, as portas flutuam (leituras dão 0xFF e o LSR diz sempre "dados prontos").
  - Antes de `register_isa`: escrever e ler de volta pelo menos dois valores no scratch register (offset 7), e/ou fazer o teste de loopback da MCR. Se falhar, o driver não se ativa.
  - Todos os ciclos de espera têm um limite de iterações.
- **A ordem é obrigatória:** configurar com as interrupções da UART desligadas (IER = 0, OUT2 = 0) → publicar o estado do driver → `register_isa(3, …)` → ligar IER/OUT2. O núcleo envia o EOI.
- **Para parar:** pôr IER e OUT2 a 0 → `irq::unregister_isa(3)` → largar o `LegacyPorts`. O `Drop` só liberta a posse das portas e não desliga a UART: se ficar ligada, as IRQ 3 continuam a chegar como inesperadas.
- **A COM1 (0x3F8) não pode ser reclamada:** continua a ser o canal de diagnóstico e de pânico do núcleo. Os caminhos de emergência nunca reconfiguram uma UART que pertença a outro dono. A saída de diagnóstico nunca se mistura com dados de user space.
- **Receção no núcleo:** `devices::uart::read(&mut [u8]) -> Result<usize, ReadError>`
  espera em contexto de thread. Devolve `Unavailable` sem COM2 e
  `DataLost` quando o hardware reporta um erro ou a fila de 256 bytes
  descarta dados. A indicação de perda antecede a próxima leitura de
  bytes em fila.
- **No QEMU:** o primeiro `-serial` é a COM1 e o segundo é a COM2.
  `cargo xtask test-uart` envia bytes para a segunda porta pela interface
  local do host e verifica os marcadores pela primeira.

### `sync::IrqSpinLock<T>` — ESTÁVEL
Fornece: CLAUDE (`kernel/src/sync/irq_spinlock.rs`). Usa: todos.
Mesma API que `SpinLock` (`new`, `lock`, `try_lock`); desliga as
interrupções enquanto o guard existe e repõe o estado anterior ao libertar.
Usar para tudo o que um handler de interrupção possa tocar. Os guards
(`SpinLockGuard`, `IrqSpinLockGuard`) são `!Send` e só são `Sync` se
`T: Sync`. **Regra:**
guards aninhados libertam-se por ordem inversa (LIFO); um `drop` fora de
ordem pode religar as interrupções com outro lock ainda preso.

### Scheduler e threads do kernel (Fase 5) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/sched/`). Usa: CODEX (timer, drivers com
threads), núcleo.
```rust
pub fn sched::spawn(name: &'static str, entry: fn()) -> Result<ThreadId, SpawnError>;
pub fn sched::spawn_with_priority(
    name: &'static str, entry: fn(), priority: Priority,
) -> Result<ThreadId, SpawnError>;
pub fn sched::yield_now();
pub fn sched::exit() -> !;          // também acontece quando `entry` volta
pub fn sched::tick();               // chamar no handler do timer
pub fn sched::current() -> ThreadId;
pub fn sched::switches() -> u64;
```
- **Timer (Codex):** o handler do IRQ do timer só tem de chamar
  `sched::tick()` (não aloca nem toma locks). Não troca de thread dentro do handler: o núcleo fá-lo no
  fim do dispatch, depois do EOI. Frequência sugerida: 100–1000 Hz.
- **Prioridade:** `Normal` recebe um tick por vez e `High` recebe dois.
  Ambas usam a mesma fila FIFO, pelo que uma thread normal pronta mantém
  a sua vez. Um `yield` voluntário cede logo o CPU quando há outra thread
  pronta. `spawn` e os processos de user space mantêm `Normal`.
- Cada thread tem 32 KiB de pilha com página de guarda; um overflow dá
  double fault com relatório (não corrompe outra thread).
- **Não preempta** enquanto houver um `SpinLock` simples preso; por isso,
  num laço longo, não seguras um `SpinLock` (usa `IrqSpinLock` com secções
  curtas, ou liberta o lock).
- Para esperar por algo **sem gastar CPU**, usar `sched::WaitQueue` (abaixo).
- Marcadores: `[sched] cooperative self-test passed`, e com a feature
  `selftest-preempt` `[sched] preemption self-test passed`;
  `selftest-thread-stack-overflow` → double fault na IST.

### `sched::WaitQueue` (Fase 5) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/sched/wait.rs`). Usa: CODEX (drivers com
leituras bloqueantes, input), núcleo (IPC, Fase 12).
```rust
pub const fn WaitQueue::new() -> WaitQueue;            // pode ser `static`
pub fn wait_until(&self, ready: impl FnMut() -> bool); // bloqueia até ready()
pub fn wake_one(&self) -> bool;                        // também em handlers de IRQ
pub fn wake_all(&self) -> usize;                       // também em handlers de IRQ
```
- `wake_one`/`wake_all` **não usam o heap** (a fila mantém o buffer; o
  scheduler reserva espaço na fila de prontas no `spawn`), por isso são
  seguros em handlers de IRQ. O `wait_until` (só em contexto de thread)
  pode alocar ao registar-se.
- Padrão: o produtor **publica primeiro** (ex.: põe o byte num buffer
  protegido por `IrqSpinLock`, ou num atómico) e **depois** chama
  `wake_one`. O consumidor chama `wait_until(|| há_dados())`.
- `ready` tem de ser barato e não pode bloquear nem tomar um `SpinLock`
  simples (pode ler atómicos ou tomar um `IrqSpinLock` curto).
- **Só em contexto de thread**, com interrupções ligadas e sem nenhum lock
  preso: **nunca num handler de IRQ** (lá usa-se `wake_one`/`wake_all`). O
  uso errado dá panic logo à entrada. Volta sempre com as interrupções
  ligadas.
- Não há wake-ups perdidos (D-046); um wake-up espúrio só faz a condição ser
  verificada de novo.
- Marcadores: `[sched] wait queue self-test passed`; com `selftest-preempt`,
  `idle + wake from IRQ work` (a thread de arranque dorme na thread idle e é
  acordada pelo handler do timer).
- **Desde a 9c:** `wait_until` regista a thread na fila **antes** de testar a condição. Um `wake_*` que chegue entre o teste e o bloqueio já não se perde (era um lost wake-up real com vários CPUs, encontrado pelo autoteste).

### Fase 6: processos, syscalls, consola e INPUT — DESENHO
Contrato completo em **`docs/FASE6.md`** (issues #46 e #50): ABI das
syscalls e códigos de erro, `UserPtr`/`copy_*_user`, handles e direitos,
`console_read`/`console_write` e `console::input_push` (driver de teclado),
arranque de `/sbin/init` a partir do initrd, e o formato `InputEvent` (24
bytes) com `input_read`/`input::push`. Sem autoridade ambiente (D-058):
o `init` recebe os handles de CONSOLE, raiz do initrd, INPUT e DISPLAY e
passa-os com `process_spawn`; não há `input_open`. O Codex pode programar
a shell, a biblioteca de syscalls e o compositor contra esse contrato.

### Memória de user: `mm::user` (Fase 6a) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/mm/user.rs`). Usa: núcleo (syscalls).
```rust
pub fn UserSlice::new(addr: u64, len: usize) -> Result<UserSlice, UserError>; // só valida o intervalo
pub fn copy_from_user(dst: &mut [u8], src: UserSlice) -> Result<(), UserError>;
pub fn copy_to_user(dst: UserSlice, src: &[u8]) -> Result<(), UserError>;
pub fn UserPtr::<T>::new(addr: u64) -> Result<UserPtr<T>, UserError>;    // T = u8..u64, i32, i64
pub fn UserPtr::<T>::read(self) -> Result<T, UserError>;
pub fn UserPtr::<T>::write(self, v: T) -> Result<(), UserError>;
// UserError::BadRange (fora da metade de user, overflow, > 1 MiB) → E_INVAL/E_FAULT
// UserError::Fault (não mapeado / sem acesso) → E_FAULT
```
- Nunca há panic por um ponteiro de user mau.
- Copiar uma vez para o kernel e só depois validar (sem TOCTOU).
- Marcador: `[mm] user-copy self-test passed`; features `selftest-smap`
  (`protection violation on read in kernel mode`) e `selftest-smep`
  (`protection violation on instruction fetch in kernel mode`).

### Eventos internos do PS/2 — INSTÁVEL

Fornece: CODEX (`kitty_ps2::Ps2Input`). A fila tem 64 entradas e entrega
`InputEvent::Key(KeyEvent)` e `InputEvent::Mouse(MouseReport)` por ordem
de descodificação. IRQ1 e IRQ12 partilham o bloco de portas. O bit AUX
do estado identifica o dispositivo que enviou o byte. Cada handler lê no
máximo um byte.

`next_input` devolve `InputEvent::Lost` antes de retomar a entrega após
perda. O consumidor limpa o estado de teclas e botões retidos. Um byte AUX
corrompido, quando a posição é conhecida, descarta o restante pacote. Um
erro que torne a posição desconhecida exige nova configuração do rato.
A entrega a processos e os timestamps dependem das futuras interfaces de
`INPUT` e de tempo monotónico.

### Raiz só de leitura do initrd (`kitty-vfs`) — INSTÁVEL

Fornece: CODEX (`fs/vfs`). O módulo de arranque vem do núcleo (#22).

A montagem aceita até 65 536 entradas USTAR, contando o cabeçalho da raiz
quando presente. Acima desse limite, devolve `Error::TooManyEntries` antes
de reservar memória para o índice.

```rust
impl<'a> InitrdFs<'a> {
    pub fn mount(bytes: &'a [u8]) -> Result<Self, Error>;
    pub fn lookup(&self, path: &str) -> Result<Inode<'a>, Error>;
    pub fn directory(&self, path: &str) -> Result<Directory<'_, 'a>, Error>;
    pub fn read_dir(&self, path: &str) -> Result<ReadDir<'_, 'a>, Error>;
}
impl File<'_> {
    pub fn read_at(self, offset: u64, destination: &mut [u8]) -> usize;
}
```

Os métodos de `InitrdFs` recebem caminhos absolutos canónicos UTF-8. A raiz
é `/`. Os restantes caminhos têm até 256 bytes depois da barra inicial.
`lookup` devolve `Inode::Directory` ou `Inode::File(File)`. `read_dir`
enumera os filhos diretos por ordem das componentes, incluindo diretórios
implícitos. `read_at` lê para um buffer Rust já validado, devolve zero no
fim do ficheiro e preserva o resto do buffer. O inode de ficheiro e as
entradas de diretório conservam o tempo de vida dos bytes do arquivo.

`Directory::lookup` e `Directory::directory` recebem um caminho canónico
relativo, não vazio, com até 256 bytes. Cada vista contém apenas as entradas
abaixo desse diretório e `Directory::read_dir` enumera os seus filhos
diretos. A vista dura enquanto o chamador puder emprestar o índice. O
núcleo valida ponteiros e direitos do handle antes de usar esta pesquisa
na futura syscall `open_at`. Esta interface é a primeira implementação da raiz do VFS.

`devices::init` cria a raiz a partir de `Platform::initrd`. O marcador
`[vfs] initrd mounted read-only` confirma que o índice foi publicado.
`[vfs] initrd archive rejected` confirma que o VFS recusou o conteúdo e
continua o arranque sem a raiz. `selftest-initrd` verifica a listagem e
os bytes de `/etc/kitty.txt` no arquivo de teste e emite
`[vfs] initrd read verified (/etc/kitty.txt)` quando ambos coincidem.

### Operações comuns do VFS (`kitty-vfs`) — INSTÁVEL

Fornece: CODEX. `FileSystem` é uma interface só de leitura implementada
por `InitrdFs`, `kitty_fat32::Fat32<R>` quando `R: ReadAt` e pela vista
emprestada de `WritableFat32<R>` quando `R: WriteAt`. Usa tipos
associados com o tempo de vida do mount para o ficheiro, a entrada e o
iterador de diretório. Não exige alocação adicional no adaptador.

- `FileSystem::open(&fs, path)` abre um ficheiro regular por caminho
  absoluto canónico. `FileSystem::read_dir(&fs, path)` enumera filhos
  diretos como `Result<Entry, kitty_vfs::Error>`.
- `ReadOnlyFile` fornece comprimento em `u64`, `is_empty` e `read_at`.
  A leitura devolve o número de bytes até ao EOF ou um erro; depois
  de erro, o buffer pode conter dados parciais e não deve ser usado.
- `EntryInfo::name` empresta o nome da própria entrada e `kind`
  distingue ficheiro e diretório. A capitalização e a comparação
  seguem as regras do backend; FAT32 continua a aceitar os seus
  nomes longos e aliases 8.3.
- Erros de caminho, ausência, tipo e I/O são `InvalidPath`, `NotFound`,
  `NotDirectory`, `NotFile` e `Read`. Erros de integridade conservam
  o diagnóstico em `Archive` ou `Fat32`. O iterador FAT32 termina
  depois de devolver uma falha de leitura ou de integridade.

As funções inerentes já existentes de `InitrdFs`, `File` e FAT32 mantêm
as assinaturas anteriores. Usar os traits explicitamente ou uma função
genérica com `F: FileSystem` para selecionar as operações comuns.
O kernel tem de validar capacidades e direitos antes de chamar a
interface. Para `open_at`, conserva a validação do caminho relativo e
o confinamento ao diretório do handle antes de resolver o caminho no
mount. Fontes imutáveis mantêm dispositivo, geometria e dados estáveis
durante a vida do mount/ficheiros. Um dono gravável exclui mutações enquanto
as vistas emprestadas existirem; sem essas vistas, pode usar o empréstimo
mutável exclusivo da interface seguinte. A interface não instala
por si um mount de disco permanente nem novos handles de processos.

O autoteste GPT/FAT32 usa a interface comum para listar a raiz, abrir o
ficheiro fragmentado, validar comprimento, ler dados e confirmar EOF.
Emite `[vfs] filesystem interface verified: directory, file, length and EOF`.
A CI exige o marcador tanto com imagem no initrd como com dispositivo
virtio-blk, nas cópias GPT principal e de reserva.

### Operações graváveis do VFS (`kitty-vfs`) — INSTÁVEL

Fornece: CODEX. `WritableFileSystem: FileSystem` acrescenta operações de
alocação/tamanho fixos com um `type Key: FileKey` sem fonte nem empréstimo:

```rust
fn open_key(&self, path: &str) -> Result<Self::Key, Error>;
fn read_key(&self, key: &Self::Key, offset: u64, out: &mut [u8]) -> Result<usize, Error>;
fn overwrite_key(&mut self, key: &Self::Key, offset: u64, input: &[u8]) -> Result<(), Error>;
fn flush(&mut self) -> Result<(), Error>;
```

Implementado para `WritableFat32<R: WriteAt>`; `FileKey` está implementado
para `kitty_fat32::FileKey`. O trait da chave só expõe len/is_empty/is_read_only
conservados, sem validar a montagem nem autorizar I/O. Não exige Clone ou
alocação adicional; o dono dos handles pode partilhar o mesmo objeto. Não
está implementado para initrd, Fat32 imutável nem SharedFile. O FileSystem
emprestado de uma montagem gravável permite open/read_dir existentes, mas
essas vistas excluem overwrite/flush/finish enquanto vivem.

Cada operação por chave usa a validação de geração/poison do dono FAT32,
antes de I/O, mesmo vazia ou no EOF. Erros de pesquisa/leitura seguem o
mapeamento comum: InvalidPath, NotFound, NotDirectory, NotFile e Read.
Bounds, ReadOnlyFile, Write, ForeignFile e Poisoned conservam-se dentro de
`Error::Fat32`, sem serem convertidos em sucesso, leitura curta ou EOF.
Uma leitura falhada pode ter alterado o destino parcialmente; só se consome
no sucesso. Uma falha de I/O durante a mutação pode ter alterado parte do disco e
inutiliza a montagem. Não há promessa de atomicidade multi-setor.

flush persiste os dados e deixa o volume sujo; não é finish nem teardown.
A conclusão limpa mantém-se específica do backend. Usar UFCS ou uma função
genérica para escolher explicitamente o flush do VFS quando também existir
um método inerente. Resize, criação/remoção e alteração de READ_ONLY ficam
fora deste contrato e terão de revogar/atualizar chaves quando implementados.

A integração de processos tem de conferir direitos/confinamento do diretório,
reter o dono exclusivo, copiar input para um buffer privado limitado antes
de I/O e serializar pedidos sem um lock que desligue IRQs durante polling.
Não se pode ativar escrita sobre o Disk/SharedFile imutável já publicado.
Leituras para user space só copiam bytes após sucesso. Shutdown revoga o
serviço antes de desmontar e libertar DMA; uma chave sobrevivente não pode
ser anexada à montagem seguinte. Esta interface não altera a ABI nem cria
handles WRITE. O autoteste NVMe/FAT32 usa agora estes traits e exige o
marcador `[vfs] NVMe writable file keys verified` nos casos de sucesso.

### Ecrã de arranque: empréstimo do framebuffer, relógio e progresso (#87) — INSTÁVEL
Fornece: CLAUDE (D-062). Usa: CODEX (`kernel/src/devices`, crate `kitty-pantufa`).
```rust
// kernel/src/bootstage.rs
pub fn bootstage::register_splash(splash: fn());   // chamar em devices::init; o 1.º registo conta
pub fn bootstage::progress() -> (u8, bool);        // (etapas feitas 0–8, arranque completo)
pub enum Stage { Memory = 1, Interrupts, Drivers, Files, Network, Firewall, Interface, Login }
// kernel/src/console
pub fn console::lend_framebuffer() -> Option<FramebufferLease>;
impl FramebufferLease {
    pub fn width(&self) -> usize; pub fn height(&self) -> usize; pub fn pitch(&self) -> usize;
    pub fn format(&self) -> PixelFormat;           // Bgra8888 | Other (ver channels())
    pub fn with_pixels_mut<R>(&mut self, f: impl FnOnce(&mut [u8]) -> R) -> R;
    pub fn color(&self, r: u8, g: u8, b: u8) -> u32;
    pub fn fill_rect(&mut self, x: usize, y: usize, w: usize, h: usize, pixel: u32);
}                                                  // Drop = devolve o ecrã à consola
// kernel/src/time.rs
pub fn time::set_tick_rate(hz: u32);               // chamar pelo driver do timer do scheduler
pub fn time::monotonic_ms() -> Option<u64>;        // None sem timer
pub fn time::sleep_ms(ms: u64) -> bool;            // false de imediato sem timer
```
- **Quando corre:** o `register_splash` guarda a função. O `kmain` cria a thread `boot-splash` depois de ligar as interrupções e de executar os autotestes do scheduler. A animação corre **em paralelo** com o resto do arranque e nunca o atrasa.
- **Em `Target`:** usar `width()`, `height()` e `pitch()` da lease. Desenhar com o slice de `with_pixels_mut`, de exatamente `pitch * height` bytes. A função de desenho corre sem migração e termina antes de dormir ou ceder o CPU.
- **Cedência por frame:** o worker chama `sched::yield_now()` depois de
  largar os guards de desenho e antes de esperar pelo prazo da próxima
  frame. Esta cedência é obrigatória mesmo se desenhar ultrapassar o
  orçamento: `sleep_ms(0)` retorna sem ceder, e as interrupções durante
  os guards não podem preemptar o worker. Assim, o progresso do arranque
  não depende de uma interrupção cair no intervalo entre duas frames.
  O Pantufa só volta a desenhar se mudar o tempo, a fase de arranque ou
  o estado de prontidão. Uma fase nova pode aparecer no mesmo tick.
  `selftest-pantufa-overrun` força o intervalo entre frames a zero; a
  CI release exige que o arranque e a animação terminem nos dois firmwares.
  Em BIOS, o ensaio de regressão usa o relógio por instruções do QEMU
  (`-icount shift=3,align=off,sleep=off`), além do arranque normal já
  testado sem essa opção.
- **Formato:** se `format()` não for `Bgra8888`, converter com `channels()` ou não animar.
- **Regras da lease:**
  - pedi-la só em contexto de thread (aloca), nunca dentro do `write_str` de uma consola registada (o lock não é reentrante);
  - largá-la sempre, ou seja, a função de splash **retorna**. Não chamar `sched::exit()` nem `mem::forget` com a lease viva: o ecrã ficaria preso;
  - a lease não é revogável. Enquanto existir, o `display_map` (abaixo) devolve `E_BUSY`.
- **Durante o empréstimo:** a consola não desenha. As mensagens do kernel e o texto de utilizador vão para a série e ficam guardados num buffer de 16 KiB. O texto de utilizador conserva a cor própria no redesenho. Quando a lease é largada, a consola limpa o ecrã e volta a escrever **o último ecrã** dessas mensagens. Esse redesenho é feito fora do lock da consola, para não desligar as interrupções durante muito tempo.
  - Um pânico durante o empréstimo só aparece na série.
  - Para mostrar o ecrã de pânico do Pantufa é preciso outro contrato (o caminho de pânico não pode tirar o ecrã ao dono da lease).
- **Relógio:** `set_tick_rate` só é chamado pelo driver que chama `sched::tick`. O tempo 0 é o momento do registo. O `sleep_ms` recusa (devolve `false`) se for chamado com as interrupções desligadas ou com um spinlock preso.
- **Relógio (pormenores):**
  - PIT e LAPIC registam a frequência depois de configurarem com sucesso o timer do scheduler. Sem timer, `monotonic_ms()` devolve `None`.
  - A resolução é de 1 tick (10 ms a 100 Hz). Chega para 20–30 fps.
- **Caminhos explícitos:**
  - sem framebuffer, `lend_framebuffer()` dá `None`;
  - sem timer, `monotonic_ms()` dá `None` e `sleep_ms` devolve `false`.

  Nos dois casos a função de splash **retorna de imediato**: nunca fica em ciclo sem relógio.
- **Arranque por omissão sem atrasos:** o splash só é registado com uma feature (por exemplo `boot-splash`). O autoteste de omissão não dorme e não toca no ecrã; o teste do empréstimo fica na feature `selftest-fb-lease` (marcador `[boot] framebuffer lease self-test passed`).
- Com framebuffer, a mesma feature verifica as entradas das tabelas ativas
  para toda a área emprestada e lê o registo PAT. A série regista
  `[mm] framebuffer HHDM self-test passed: writable, NX, supervisor, write-combining`.
  Sem framebuffer, o arranque continua e a série omite este marcador.
- **Etapas (`progress()`):**
  - hoje o núcleo marca `Memory`, `Drivers`, `Files` (initrd validado) e `Interrupts`, e `ready` no fim do arranque;
  - `Network`, `Firewall`, `Interface` e `Login` chegam nas fases respetivas.

### Fase 10: objeto DISPLAY para o compositor (#74) — INSTÁVEL

- **Autoridade:** /sbin/init recebe o handle 3 quando o framebuffer do
  Limine cabe num intervalo de páginas validado. Os direitos iniciais são
  `MAP | TRANSFER` (tipo 6 em `handle_info`). O init pode entregá-lo a
  um compositor com `process_spawn(..., SPAWN_MOVE)`. O MOVE de um
  DISPLAY já mapeado devolve `E_BUSY`. O fecho consome o handle.
- **Entrega:** a syscall 14, `display_map(h, out) -> 0`, exige `MAP`
  num handle DISPLAY. O núcleo escolhe um intervalo livre, grava 40 bytes
  em `out` e instala as páginas de user como RW, NX e write-combining.
  As páginas continuam propriedade do framebuffer. A biblioteca
  `kitty-syscall` expõe `display_map(h) -> Result<DisplayInfo, Error>`.

  ```rust
  #[repr(C)] pub struct DisplayInfo {
      pub base: u64,    // endereço do primeiro píxel
      pub len: u64,     // bytes utilizáveis = pitch * height
      pub width: u32, pub height: u32, pub pitch: u32,
      pub format: u32,  // 1 = BGRA8888; 0 = usar as máscaras
      pub red: u16, pub green: u16, pub blue: u16, // (shift << 8) | size
      pub reserved: u16, // zero
  }
  ```

- **Páginas:** o núcleo guarda o intervalo alinhado que cobre o primeiro
  píxel e todos os bytes da imagem. O intervalo cabe inteiro numa entrada
  `FRAMEBUFFER` do Limine e tem no máximo 256 MiB. O núcleo verifica o
  mapeamento WC no HHDM e limpa todo o intervalo, incluindo o alinhamento
  das páginas, antes da entrega.
- **Erros:** `E_BADHANDLE` para um handle inválido ou de outro tipo,
  `E_PERM` sem `MAP`, `E_BUSY` se a concessão estiver ocupada,
  `E_FAULT` para um destino inacessível, `E_NOMEM` quando faltam páginas
  ou espaço e `E_NOENT` se o framebuffer deixou de estar disponível para
  mapear. A descrição em `out` é válida após sucesso. Um erro liberta a
  lease e revoga quaisquer páginas que já tenham sido instaladas.
- **Revogação:** a única thread do processo revoga o intervalo sob o lock
  do espaço de endereçamento. O `Drop` também pode revogá-lo depois de a
  thread ser recolhida. O núcleo ordena as escritas WC, remove as entradas
  registadas e aguarda a confirmação da invalidação TLB dos outros CPUs
  antes de devolver a lease. A consola retoma o desenho e reproduz as
  mensagens do empréstimo.
- **Ensaio:** `cargo xtask test-display` arranca uma imagem de teste em
  Ring 3, confirma um MOVE autorizado, captura dois quadros no QEMU e
  verifica a devolução do ecrã pelo fecho e pela saída do processo.

### Arte e ecrã de arranque (`kitty-pantufa`) — INSTÁVEL

Fornece: CLAUDE (`art/pantufa`). Usa: CODEX (ecrã de arranque, compositor).
`no_std`, sem `unsafe`, sem alocação: todos os buffers são do chamador.
Referência visual de todos os ecrãs: `docs/identidade/pantufa.html`.

```rust
pub struct Canvas<'a>;                       // índices de paleta, 1 byte/píxel
impl<'a> Canvas<'a> {
    pub fn new(width: usize, height: usize, px: &'a mut [u8]) -> Option<Self>;
}
pub struct BootSplash;                       // ~12 KiB: static ou heap
impl BootSplash {
    pub const fn new() -> Self;
    pub fn draw(&mut self, scene: &mut Canvas<'_>, t_ms: u32,
                stages_done: u8, ready: bool) -> BootFrame;
}
pub struct BootFrame { pub brightness: u8, pub finished: bool }
pub struct Target { pub width: usize, pub height: usize, pub pitch: usize }
pub fn present_bgra(scene: &Canvas<'_>, quarters: u8, dst: &mut [u8],
                    target: Target) -> Result<usize, PresentError>;
```

A cena tem `SCENE_WIDTH`×`SCENE_HEIGHT` (320×180) índices da paleta de
16 cores (`palette::PALETTE`; `palette::TRANSPARENT` = vazio).
`present_bgra` escala pelo maior fator inteiro que cabe, centra, pinta as
margens com a cor da noite e aplica o brilho `quarters` (0–4) dos fades.
Preserva os bytes de padding de cada linha e recusa alvos inválidos.

Contrato do arranque: `t_ms` conta desde o início do ecrã;
`stages_done` (0–8) acende uma pegada por fase real (memória,
interrupções, drivers, ficheiros, rede, firewall, interface, login);
`ready` deixa o gato saltar. Até 1,95 s a cena segue o relógio. Depois,
se `ready` ainda não chegou, o gato fica agachado em loop. O fim
(`finished`) chega 1,35 s depois de `ready` (3,3 s no total se o sistema
já estiver pronto). A animação nunca atrasa o arranque. Os sons, quando
existirem, tocam aos 1,5 s (jingle) e aos 2,38 s (miau) de tempo de cena.

Com a opção `pantufa`, `FrameBuffer::bgra_view` empresta em exclusivo
as linhas validadas e devolve o pitch apenas para canais B, G e R com
8 bits nas posições 0, 8 e 16. O consumidor usa a largura e altura do
mesmo `FrameBuffer`. No fim, `console::attach_framebuffer` recebe a
propriedade do framebuffer. A saída série mantém-se ativa durante
todo o arranque.

`cargo run -p kitty-pantufa --example boot_png` grava frames em
`target/pantufa/` para rever a arte sem arrancar o sistema.

Outras cenas e peças (mesma cena de 320×180, mesma paleta):

```rust
pub struct Room;          // ~64 KiB: static ou heap, nunca por valor na pilha
impl Room {
    pub const SOFA_SPOT: (f32, f32);
    pub fn build(&mut self, sky: Sky, lamp_on: bool); // só redesenha se mudar
    pub fn draw(&mut self, scene: &mut Canvas<'_>, t_ms: u32);
    pub fn sleeping_cat(t_ms: u32) -> CatStyle;       // o gato do sofá
}
pub struct Shutdown;      // ~77 KiB com a sala
impl Shutdown {
    pub fn draw(&mut self, scene: &mut Canvas<'_>, t_ms: u32, done: bool) -> BootFrame;
}
pub struct PanicScene;    // ~11 KiB: static, para o panic não precisar de memória
impl PanicScene {
    pub fn draw(&mut self, scene: &mut Canvas<'_>, kind: PanicKind,
                code: &str, details: &[&str], t_ms: u32);
}
pub fn draw_cat(scene, &mut CatSprite, x, y, &CatStyle); // Sit, Back, Curl, Stretch, Ball, Walk, Puff
pub fn draw_head(scene, &mut HeadSprite, x, y, scale, &HeadStyle); // login, notificações, botão iniciar
```

`Room` desenha a sala uma vez e, por frame, só o tempo lá fora (chuva à
noite, nuvens de dia, pássaros ao pôr do sol) e o vapor da caneca; o
gato vai por cima, em `SOFA_SPOT`. `Shutdown` segue a mesma regra do
arranque: com `done` ainda falso, o gato dorme em loop e o ecrã só fica
negro (`finished`) 400 ms depois de `done`. `PanicScene` desenha sem
relógio (`t_ms = u32::MAX` dá o frame final), mostra até
`PANIC_MAX_LINES` (7) linhas de até `PANIC_MAX_CHARS` (50) carateres e
corta o resto; quem chama decide o texto e não deve pôr endereços que o
user space possa ler. No kernel, a `PanicScene` e o buffer de 57 600
bytes da cena ficam em `static`s reservados no arranque (o panic pode
correr numa pilha IST de 16 KiB) e acedem-se com `try_lock`. `Room`,
`Shutdown` e `PanicScene` não têm `Default`: só se criam com `new()` em
contexto `const`.
`cargo run -p kitty-pantufa --example scenes_png` grava as poses e as
cenas em `target/pantufa/`.

### Aleatoriedade: `rng` e `kitty-crypto` (Fase 8a) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/rng.rs`, crate `crypto/` = `kitty-crypto`, D-066). Usa: núcleo (ASLR, KASLR, chaves) e user space (`random_fill`).
```rust
pub fn rng::fill(out: &mut [u8]);     // seguro em qualquer contexto
pub fn rng::u64() -> u64;
pub fn rng::below(bound: u64) -> u64; // sem enviesamento
pub fn kitty_crypto::sha256::sha256(data: &[u8]) -> [u8; 32];
pub fn kitty_crypto::chacha20::{block, xor_stream};
pub fn kitty_crypto::{wipe, ct_eq};   // apagar segredos; comparar em tempo constante
```
- **Syscall 8, `random_fill(buf, len)`:** até 512 bytes por chamada, sem handle (não dá autoridade nenhuma).
- **Arranque:** `[rng] seeded (RDSEED n words, RDRAND n words, r rejected, j jitter samples)`, com `-- WARNING ... weak entropy` se não houver fonte de hardware de confiança.
- **Testes no host:** `cargo test -p kitty-crypto` corre os vetores oficiais (FIPS 180-4, RFC 8439), o "um milhão de a" e as fronteiras do padding. Isto responde ao ponto 4 da revisão do #80: o adaptador de host deixa de ser preciso, porque o crate já é testável no host.

### Syscalls (Fase 6c) — INSTÁVEL (ABI de user)
Fornece: CLAUDE (`kernel/src/syscall`, D-063). Usa: CODEX (biblioteca de syscalls em `userland/`, shell).
- **Entrada:** `syscall`. O número vai em `rax`, os argumentos em `rdi, rsi, rdx, r10, r8, r9` e o resultado em `rax` (`< 0` = erro, D-049). O `rcx`/`r11` são destruídos; todos os outros registos são preservados.
- **Números e erros:** ver a tabela em `docs/FASE6.md` §3. A ABI é estável.
- **Rust em user space:** `kitty-syscall` fornece as chamadas 0–13,
  handles, direitos e os registos de grant e de INPUT. As contagens
  são verificadas antes de indexar buffers. Os códigos negativos
  chegam ao chamador sem perder os valores desconhecidos.
  Também expõe `display_map` (14) e as chamadas de memória partilhada
  (15–18).
- O processo começa com o handle `0` = CONSOLE (`READ|WRITE|DUP|TRANSFER`).
- Um handle é um `u32` (índice + geração). Depois de `handle_close`, o número **nunca mais** é válido.
- **`console_write`:** até 4096 B. Os caracteres de controlo (exceto `\n` e `\t`) e os invisíveis aparecem como `?`; o texto de user tem `[u] ` na série. **`console_read`:** devolve no máximo 512 B por chamada.
- **`console_read`:** bloqueia até haver pelo menos 1 byte. Um processo morto enquanto espera acaba na mesma.
- **Do lado do kernel (driver de teclado):** `console::input_push(&[u8])`, que é seguro em IRQ e não usa heap. O buffer tem 4 KiB e, quando está cheio, descarta os bytes novos (`console::input_dropped()`).
- **Marcador:** `[syscall] self-test passed`. Também aparece `[user] hello from ring 3 via syscall`, escrito pelo próprio programa.

### Memória partilhada: objeto MEMORY (Fase 12a, D-074) — INSTÁVEL (ABI de user)
Fornece: CLAUDE (`kernel/src/mm/shared.rs`, `kernel/src/proc/memory.rs`). Usa: CODEX (`kitty-syscall`, compositor e aplicações).
- **Syscalls** (tabela em `docs/FASE6.md` §3):
  - `mem_create(len) -> h` (15): páginas a zeros, `len` arredondado para cima a 4 KiB. O handle tem `READ|WRITE|MAP|TRANSFER|DUP`. `E_INVAL` com 0, `E_TOOBIG` acima de 16 MiB, `E_NOMEM` sem memória, acima do limite do sistema (64 MiB vivos ao todo) ou acima da quota do grupo do processo (16 MiB vivos) ou do pool das aplicações (D-079);
  - `mem_map(h, flags) -> endereço` (16): mapeia o objeto inteiro. Exige `READ` e `MAP`; com `flags = 1` o mapeamento é de escrita e exige também `WRITE`. Outros bits de `flags` dão `E_INVAL`. **Nunca é executável.** O endereço é escolhido pelo kernel, a partir de um ponto aleatório por processo, e há sempre uma página de guarda a seguir. No máximo 128 mapeamentos por processo (o compositor mapeia os buffers de todos os clientes, D-077), e cada objeto só pode estar mapeado uma vez em cada processo (`E_BUSY`);
  - `mem_unmap(addr) -> 0` (17): `addr` tem de ser o início de um mapeamento, senão `E_INVAL`;
  - `mem_size(h) -> bytes` (18): qualquer handle MEMORY.
- `handle_info` dá o tipo **7** (MEMORY).
- Em `kitty-syscall`, `MEMORY_KIND` identifica o objeto e `MemoryAccess`
  seleciona a leitura ou a leitura/escrita. `mem_map` devolve o endereço
  base, sem construir uma referência Rust sobre memória partilhada.
- **Reserva física:** a triagem `can_commit` não é uma reserva. Para cada página do objeto, `alloc_frame_reserving(RESERVE_FRAMES)` verifica a contagem e aloca sob o mesmo lock PMM; devolve `None` se consumir a reserva. O autoteste do PMM verifica a recusa no limite e a devolução da página.
- **Partilhar:** um handle MEMORY passa-se como qualquer outro, por `process_spawn` (COPY/MOVE) e, na 12b, por canais. Para dar acesso só de leitura: `handle_dup(h, READ|MAP|…)` sem `WRITE`. Quem recebe esse handle só consegue mapeamentos só de leitura; uma escrita é uma falta de página.
- **Vida:** o mapeamento mantém o objeto vivo depois de o handle ser fechado (como num ficheiro mapeado). As páginas voltam ao kernel quando não há handles nem mapeamentos.
- **Conteúdo não é de confiança:** dois processos podem escrever a mesma página ao mesmo tempo. Quem lê dados de outro processo copia-os primeiro e só depois os valida (nunca valida e depois lê de novo).
- **Marcador:** `[shm] self-test passed: MEMORY shared between two processes, read-only handle cannot write, every page freed`, em cada arranque.

### Canais de mensagens: objeto CHANNEL (Fase 12b, D-075) — INSTÁVEL (ABI de user)
Fornece: CLAUDE (`kernel/src/proc/channel.rs`). Usa: CODEX (`kitty-syscall`, init, compositor e aplicações).
- **Syscalls** (tabela em `docs/FASE6.md` §3):
  - `channel_create() -> h0 | h1 << 32` (19): duas pontas ligadas, cada uma com `READ|WRITE|TRANSFER|DUP`. Tipo **8** no `handle_info`. `E_NOMEM` acima de 256 canais no sistema ou de 64 canais vivos criados pelo grupo do processo, ou do pool das aplicações (quota, D-079);
  - `channel_send(h, buf, len, handles, n) -> 0` (20): exige `WRITE`. Até **512 bytes** e **8 handles**. `handles` aponta para `n` pares `{u32 handle, u32 direitos}`;
  - `channel_recv(h, buf, len, handles, max, flags) -> bytes | n << 32` (21): exige `READ`. Escreve os números dos handles recebidos como `u32` em `handles`. Bloqueia até haver uma mensagem, salvo com `flags = 1` (`E_AGAIN` se estiver vazio).
- **Transferência de handles (D-058):**
  - cada handle enviado precisa de `TRANSFER` e **sai** da tabela do emissor;
  - chega com os direitos indicados, que têm de estar contidos nos que o emissor tinha. Nunca há escalada;
  - é tudo ou nada: se um handle falha, nenhum sai, e a mensagem não é enviada.
- **Recusas:**
  - uma ponta do próprio canal não pode viajar nele (`E_INVAL`);
  - um DISPLAY mapeado pelo emissor não sai (`E_BUSY`, como no `process_spawn`);
  - handle repetido na lista (`E_INVAL`);
  - **sem ciclos (`E_BUSY`):**
    - mensagens com pontas de canal não vão para um lado cuja ponta esteja dentro de outra mensagem ("em voo");
    - uma ponta com mensagens com pontas na fila não pode ser enviada.
    Na prática: passa-se primeiro a ponta e só depois se manda o que ela deve receber, ou espera-se que seja entregue.
  - **Ao dar cópias de uma ponta (`handle_dup`), tira-se o `TRANSFER`:** quem tiver uma cópia com `TRANSFER` pode deixá-la numa fila que nunca é lida e assim bloquear esse lado para receber pontas.
- **Filas:**
  - 16 mensagens por sentido. Com a fila cheia, `send` devolve `E_AGAIN` e nunca bloqueia;
  - se a reserva de memória da fila falhar, `send` devolve `E_NOMEM` antes de retirar os handles do emissor;
  - as mensagens já enviadas continuam a poder ser lidas depois de o emissor fechar a sua ponta. Só quando a fila está vazia é que `recv` devolve `E_CLOSED`;
  - se a ponta destinatária já estiver fechada quando a fila é reservada, `send` devolve `E_CLOSED` e o emissor conserva os handles.
  - se a reserva e a transferência forem concluídas, um fecho concorrente pode descartar a mensagem e os handles. Nesse caso, o envio devolve sucesso, tal como quando o destinatário fecha com mensagens ainda na fila.
- **Receção:**
  - se a mensagem não couber em `len`/`max`, devolve `E_TOOBIG` e a mensagem fica na fila;
  - se não houver lugar ou falhar a reserva de memória da tabela de handles, devolve `E_NOMEM` e a mensagem também fica;
  - se um ponteiro de user for inválido, a mensagem perde-se (`E_FAULT`), e os handles inseridos são fechados outra vez;
  - um processo morto enquanto espera em `recv` acaba na mesma.
- Em `kitty-syscall`, `ChannelGrant` descreve os handles a transferir.
  `channel_recv` aceita `ReceiveMode` e devolve um `ChannelMessage`
  com os prefixos válidos dos buffers. O chamador passa a deter os
  handles recebidos e fecha os que não guardar.
- **Marcador:** `[ipc] self-test passed: channel messages and handle transfer between processes, rights only shrink, blocked receiver woken and killable`, em cada arranque.
- **Latência (12c, D-076):** `[ipc] latency: ~N cycles per send + receive in one process, ~M cycles per round trip between two processes`, em cada arranque. É uma medida, não um limite: o teste não falha por valores altos. Com o ecrã de arranque ativo, aparece `[ipc] latency: not measured (boot screen running)`.

### Programas assinados (Fase 16, D-084) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/proc/signed.rs`, assinador `xtask/src/signing.rs`, assinatura Ed25519 em `kitty-crypto` com a feature `sign`, só no host). Usa: CODEX (empacotamento do initrd, programas de user space).
- **Formato:** o ficheiro ELF, sem alterações, seguido de um **trailer de 80 bytes**:

  | Offset a contar do fim | Bytes | Campo |
  |---|---|---|
  | −80 | 64 | assinatura Ed25519 |
  | −16 | 8 | magic `KITTYSIG` |
  | −8 | 4 | versão, u32 LE = 1 |
  | −4 | 4 | reservado, 0 |
- **Mensagem assinada:** `"kitty-os signed elf v1\0"` (23 bytes, com o zero) seguido de `SHA-512(ELF)` (64 bytes). O ELF é tudo o que vem antes do trailer.
- **Chave:** só a que está embutida no kernel. Nunca vem do ficheiro nem do user space.
- **Recusas:** dão `E_BADSIG` (−11):
  - sem trailer;
  - versão ou campo reservado desconhecidos;
  - assinatura inválida.
- **Estado: APLICADA.** O `/sbin/init` e o `process_spawn` só correm programas assinados com a chave da build. Os loaders de ELF ignoram bytes depois dos segmentos, por isso o trailer não muda nada no carregamento (e o loader do kernel só recebe a parte ELF).
- **Como assinar** (xtask):
  - o `shell-initrd`, o `test-shell` e o `test-display` já assinam o `/sbin/init` que empacotam;
  - **um programa novo no initrd tem de ser assinado** no empacotamento: `crate::signing::sign_file(&caminho)?` depois de o copiar, ou `cargo xtask sign <elf>...` para um initrd feito à mão;
  - a chave é local: `build/signing/ed25519.seed` (gerada na primeira vez, fora do git), ou o ficheiro indicado por `KITTY_SIGNING_KEY` (um **caminho** para 32 bytes, a semente Ed25519);
  - o kernel construído pelo xtask embute a chave pública (`KITTY_SIGNING_PUBKEY`, 64 dígitos hex). Um kernel construído sem ela (`cargo build` direto) não confia em chave nenhuma e recusa todos os programas.
- **Mensagens:** um `init` sem assinatura válida dá `[init] /sbin/init missing or invalid (/sbin/init is not signed with this build's key)`. Um kernel construído sem chave dá `(... this kernel was built without a signing key (build it with cargo xtask))`.

### Registo de auditoria (Fase 15, D-080) — INSTÁVEL (ABI de user)
Fornece: CLAUDE (`kernel/src/audit`). Usa: CODEX (`kitty-syscall`, `init`, a aplicação que mostra o registo).
- **Handle AUDIT** (tipo **9** no `handle_info`): o `init` recebe um no arranque, com `READ|TRANSFER` (sem `DUP`). Vem depois do DISPLAY, por isso o número muda conforme haja ecrã: procurar pelo tipo 9. Só há um por arranque. Cada handle tem a sua posição de leitura e começa no primeiro registo.
- **`audit_read(h, buf, max) -> n`** (23): escreve até `max` registos (≤ 16), cada um com 40 bytes, e devolve quantos escreveu (0 = nada novo). Precisa de `READ`. Outro tipo de handle dá `E_INVAL`. Valida o buffer inteiro primeiro; se a cópia falhar, nada é consumido.
- **Registo** (little-endian):

  | Offset | Tipo | Campo |
  |---|---|---|
  | 0 | u64 | `seq` |
  | 8 | u64 | `time_ns` |
  | 16 | u32 | `pid` |
  | 20 | u32 | `uid` |
  | 24 | u16 | `kind` |
  | 26 | u16 | reservado (0) |
  | 28 | u32 | `object` |
  | 32 | i32 | `result` |
  | 36 | u32 | `count` |
- **`kind`:**
  - 0 LOST: `object` registos perdidos;
  - 1 CAPACIDADE RECUSADA: `object` = número da syscall que deu `E_PERM`;
  - 2 QUOTA: `object` = 0 MEMORY, 1 canais, 2 processos;
  - 3 SPAWN: `object` = pid do filho;
  - 4 FALHA: `object` = vetor da CPU;
  - 5 SUPRIMIDOS: `object` recusas do grupo de quota deste processo que passaram o limite de 32 por segundo e não ficaram registadas.
- **Regras:**
  - o anel guarda 256 registos e, quando está cheio, escreve por cima do mais antigo. Um leitor atrasado recebe primeiro um LOST;
  - um evento igual ao último (mesmo processo, tipo, `object` e resultado) só incrementa o `count` desse registo enquanto nenhum leitor o recebeu. Depois disso, uma repetição é um registo novo;
  - as recusas (`E_PERM`) têm um limite de 32 registos por segundo por grupo de quota. As que passam o limite são contadas e aparecem num SUPRIMIDOS antes da recusa seguinte que fica registada;
  - nunca há endereços do kernel.
- **Marcador:** `[audit] self-test passed: …`, em cada arranque.

### Relógio e espera em vários objetos (Fase 13, D-078) — INSTÁVEL (ABI de user)
Fornece: CLAUDE (`kernel/src/time.rs`, `kernel/src/proc/wait.rs`, `sched::wait::wait_any`). Usa: CODEX (compositor, `kitty-syscall`).
- **`clock_now() -> ns`** (7): nanossegundos desde que o temporizador do scheduler arrancou, com a resolução de um tick (10 ms a 100 Hz). Sem temporizador dá `E_NOENT`. Não recebe handle, porque não dá autoridade sobre nada. Mais tarde (TSC calibrado) a resolução melhora, sem mudar a ABI.
- **`object_wait(handles, n, timeout_ms) -> máscara`** (22):
  - `handles` aponta para `n` (≤ 32) handles `u32`, cada um com `READ`, de um CHANNEL ou do INPUT. Outro tipo dá `E_INVAL`; acima de 32, devolve `E_TOOBIG`;
  - devolve a máscara dos que estão **prontos**: o bit `i` corresponde ao handle `i`. Um CHANNEL está pronto com uma mensagem na fila **ou** com a outra ponta fechada (o `recv` dá então `E_CLOSED`). O INPUT está pronto com eventos ou com o marcador de perda;
  - **não consome nada:** só diz quem ler a seguir. Ler continua a ser `channel_recv`/`input_read`;
  - `timeout_ms = 0` só verifica; `u64::MAX` espera sem limite. Um valor finito precisa de temporizador (senão `E_INVAL`) e, quando acaba, a função devolve 0. O prazo é arredondado para cima até ao tick seguinte, por isso nunca acaba antes do tempo (pode acabar até um tick depois);
  - `n = 0` com um timeout finito funciona como um `sleep`; `n = 0` sem limite dá `E_INVAL`;
  - um processo morto enquanto espera acaba na mesma.
- O compositor pode incluir na mesma espera os 24 canais de clientes,
  o canal de controlo e o INPUT previstos na D-077.
- Em `kitty-syscall`, `object_wait` recebe uma lista de `Handle` e um
  `WaitTimeout`. Uma duração finita é arredondada para cima ao
  milissegundo. O resultado `ReadyObjects` pode ser consultado por
  posição ou como máscara `u32`.
- **Marcador:** `[wait] self-test passed: clock_now, object_wait masks and timeout, blocked waiter woken by another process and killable`, em cada arranque.

### INPUT: `input::push` e `input_read` (Fase 6e) — INSTÁVEL
Fornece: CLAUDE (`kernel/src/input.rs`, D-065). Usa: CODEX (driver PS/2 e, mais tarde, USB HID e o compositor).
```rust
#[repr(C)] pub struct input::InputEvent { pub time_ns: u64, pub kind: u16, pub code: u16,
                                          pub value: u32, pub dx: i32, pub dy: i32 } // 24 B
pub const KIND_KEY: u16 = 1; pub const KIND_MOUSE: u16 = 2; pub const KIND_LOST: u16 = 3;
pub fn input::push(event: InputEvent);                 // rato (e teclas sem texto): seguro em IRQ, sem heap
pub fn input::push_key(event: InputEvent, text: &[u8]); // tecla + o texto do layout; o kernel decide o destino
pub fn input::dropped() -> u64;          // eventos descartados (diagnóstico)
```
- **Driver (Codex):** converte cada `kitty_ps2::InputEvent` e chama `input::push_key`, para as teclas, ou `input::push`, para o rato. **Já não chama `console::input_push` diretamente.** O kernel encaminha o texto para a consola só enquanto ninguém estiver a ler o INPUT; depois da primeira `input_read` do dono, o texto deixa de chegar à consola (anti-keylogger).
- **Conversão:** Uma tecla vira `kind=1`, `code=KeyCode` e `value` 0/1/2; o rato vira `kind=2`, com os botões em `value` e Y positivo para cima. Se um eixo PS/2 tiver overflow, o seu delta é zero e o outro eixo e os botões são preservados. Uma tecla momentânea (como Pause) publica pressão e libertação. O `time_ns` fica a 0 por agora; o kernel passa a preenchê-lo quando o relógio do #94 entrar.
- **Leitor:** o handle INPUT tem `READ|TRANSFER`, **sem `DUP`**. O `/sbin/init` recebe-o como **handle 2** e passa-o ao compositor com `SPAWN_MOVE`. A syscall 13, `input_read(h, buf, max ≤ 32)`, bloqueia até haver pelo menos 1 evento.
- **Perda:** a fila tem 256 eventos. Quando está cheia, os eventos novos são descartados. Depois de o leitor ter lido todos os eventos que estavam na fila, recebe um `KIND_LOST`, que serve para repor o estado das teclas e dos botões.
- **Troca de dono:** a fila é esvaziada sempre que o handle é fechado, o dono morre ou o handle é movido. O dono seguinte nunca vê eventos do anterior.
- **Marcador:** `[input] self-test passed`.

### Relatórios USB HID boot (Fase 11, D-158) — INSTÁVEL

`kitty_usb_hid::Configuration` lê o valor da configuração e lista as
interfaces boot com o respetivo protocolo, configuração alternativa,
endpoint interrupt IN, tamanho e intervalo. O descodificador limita-se
ao `wTotalLength` e aos descritores da interface em análise. Os limites
que dependem da velocidade do dispositivo ficam no transporte.

`kitty_usb_hid::Keyboard` guarda uma instância por interface boot. O
transporte seleciona o protocolo boot antes de entregar relatórios de
oito bytes a `update`. O resultado indica os usages Keyboard/Keypad
largados e premidos. Uma falha conserva o último estado válido. O
transporte usa `reset` ao perder a interface para largar as teclas que
continuam marcadas como premidas.

`kitty_usb_hid::MouseReport::decode` lê os três botões e os dois eixos
relativos nos primeiros três bytes de um relatório boot do rato. A
conversão para códigos e coordenadas de INPUT pertence à integração.

`kitty_usb_hid::KeyboardInput` converte os relatórios para `kitty_ps2::KeyEvent`,
o vocabulário de posições físicas já usado por INPUT. `update(bytes, emit)`
emite libertações antes de pressões, modificadores antes das restantes teclas,
e funde usages que representam a mesma posição. Não repete eventos de teclas
mantidas. Relatórios inválidos não emitem eventos nem alteram o estado.
`reset(emit)` liberta as teclas mapeadas. Usages sem código conhecido são ignorados.

A feature `usb-hid-input` expõe `devices::usb_hid::Keyboard`: guardar uma
instância por interface, entregar relatórios a `report` e chamar `disconnect`
na perda do dispositivo. O adaptador usa o layout PT-PT e `input::push_key`;
o texto segue a política do núcleo. A desconexão limpa também os acentos
pendentes. `mouse_report` usa `input::push`, converte Y para positivo para cima
e `mouse_disconnect` liberta os botões. A feature só fornece a integração;
a enumeração e o serviço permanente pertencem ao transporte.

[Descritores HID 1.11, apêndice E](https://www.usb.org/sites/default/files/hid1_11.pdf#page=80).

### Enumeração USB 2 por xHCI (Fase 11) — INSTÁVEL

Depois de Address Device, `device_descriptor_prefix` recebe oito bytes
e guarda o tamanho anunciado pelo endpoint zero. `device_descriptor`
aplica o tamanho através de Evaluate Context e lê o descritor completo.
`configuration_descriptor(slot, index, buffer, polls)` recebe o conjunto
de descritores da configuração indicada, até 1024 bytes, e devolve o
comprimento. O chamador passa esses bytes ao parser HID. As operações
usam a mesma concessão DMA e verificam slot, endpoint e TRB da conclusão.
Uma falha de protocolo exige parar e reiniciar a fila antes de reutilizar
a memória. Buffer de configuração curto devolve erro antes do pedido
completo e conserva a fila utilizável.

`select_configuration(slot, value, polls)` aplica o valor não nulo
validado no descritor. Depois, `select_boot_protocol(slot, interface, polls)`
seleciona o protocolo boot de uma interface HID validada. Estes pedidos
verificam o estágio Status IN e reutilizam o mesmo anel de controlo.

`configure_interrupt_in(slot, InterruptEndpoint, polls)` acrescenta um endpoint
interrupt IN ao contexto xHCI. Suporta USB 2 direto, pacotes de 1–64 bytes
(até 8 em baixa velocidade) e uma transação por intervalo. O chamador já
validou os descritores e selecionou configuração e protocolo boot.
`submit_interrupt_read(slot)` publica um pedido. Até à conclusão, a fila
recusa outro pedido nesse dispositivo, comandos e resets de portas; `stop` continua disponível.
`poll_interrupt_read(slot, output)` exige um buffer com capacidade para o
pacote máximo, devolve `None` durante NAK e `Some(bytes)` após conclusão.
Só copia os bytes recebidos; aceita Short Packet com residual válido e
verifica slot, endpoint e ponteiro do TRB. Conclusões inválidas exigem
teardown. Disable Slot liberta o endpoint; os anéis e dados continuam na
concessão `ADDRESS_DMA_BYTES`, sem aumentar o seu tamanho.

A fila retém até dois dispositivos USB 2. Reservar `ADDRESS_DMA_BYTES`
por dispositivo após os bytes de `command_queue_dma_bytes`; o segundo
endereçamento recusa uma concessão incompleta antes de escrever contextos.
Estado de enumeração, contextos, anéis e dados são independentes por slot.
Cada dispositivo pode ter um pedido interrupt pendente. Comandos e pedidos
de controlo continuam serializados e só são aceites sem pedidos pendentes.
O chamador deve percorrer todos os slots pendentes: `poll_interrupt_read`
devolve `None` se o próximo evento válido for de outro dispositivo, sem o
consumir. Mesmo nesse caso verifica slot, endpoint, ponteiro e residual.
`DeviceCapacity` indica que ambos os contextos estão ocupados. Disable Slot
liberta apenas o contexto correspondente e permite reutilizar a região.
`PortInUse` recusa endereçamento ou reset de uma porta com dispositivo retido.

`OwnedCommandQueue<R, M>::prepare_owned(registers, window_bytes, memory)`
retém ambas as concessões por valor; em erro devolve `(registers, memory, error)`.
`registers()` permite o reset enquanto a memória continua retida e
`into_parts()` devolve registos e DMA depois de paragem, quiescência PCI e reset.
`CommandQueue<'a, R, M>` continua a ser a vista com registos emprestados;
`prepare` e `into_dma` mantêm as assinaturas anteriores. A posse dos registos
não altera os requisitos de teardown e libertação pelo dono PCI.

### Ficheiros, ELF e `process_spawn` (Fase 6d) — INSTÁVEL (ABI de user)
Fornece: CLAUDE (`kernel/src/proc/{elf,fs,spawn}.rs`, D-064). Usa: CODEX (`/sbin/init`, shell, biblioteca de syscalls).
- **O `/sbin/init`** é lido do initrd e arranca com o handle `0` = CONSOLE (`READ|WRITE|DUP|TRANSFER`), o handle `1` = DIR da raiz (`READ|EXEC|DUP|TRANSFER`) e o handle `2` = INPUT (`READ|TRANSFER`).
  - Para lançar a shell: `open_at(1, "bin/sh", READ|EXEC)` → `process_spawn(h, grants, n)`.
  - Linhas de arranque: `[init] /sbin/init started (pid N)` ou `[init] /sbin/init missing or invalid (<razão>)`.
- **PIE estático (Fase 8b, D-067):** um `ET_DYN` sem intérprete é carregado numa **base aleatória** (a partir de 4 GiB, em 2^24 páginas).
  - O `PT_DYNAMIC` só pode ter relocações `R_X86_64_RELATIVE`, alinhadas a 8 e em segmentos escrevíveis.
  - É recusado se tiver `DT_NEEDED`, PLT/`DT_JMPREL` ou `TEXTREL`, ou relocações de outro tipo.
  - A imagem pode ocupar no máximo 64 MiB.
  - Para gerar: `-C relocation-model=pie` e ligar com `-static-pie` (ou `--pie --no-dynamic-linker`), sem PLT.
- **Pilha (8b):** o topo é aleatório, até 256 MiB abaixo de `0x0000_7FFF_FFFF_0000`. O RSP inicial fica até 4 KiB abaixo do topo, alinhado a 16. Os programas não podem presumir nenhum endereço da pilha.
- **Formato do executável:** ELF64 x86_64, `ET_EXEC` ou `ET_DYN` (PIE estático, ver acima), sem intérprete e sem TLS. Só o PIE pode ter `PT_DYNAMIC`. Um `ET_EXEC` não pode ter segmentos na janela da pilha (os ~256 MiB abaixo de `0x0000_7FFF_FFFF_0000`). Até 16 `PT_LOAD`, nunca W+X, sem dois segmentos na mesma página, todos entre 1 MiB e `0x7FFF_FFFF_F000`. A entrada fica num segmento executável. Até 64 MiB de memória e até 16 MiB de ficheiro.
- **Pilha:** 64 KiB, com página de guarda por baixo e RSP alinhado a 16 na entrada. O topo é aleatório desde a 8b (ver acima).
- **No arranque do processo:** todos os registos a zero; ainda não há `argv`/`envp` (virão num contrato próprio).
- **Números das syscalls:** 9–12, ver a tabela em `docs/FASE6.md` §3.
- **Marcador:** `[proc] ELF loader and process_spawn self-test passed`.
- **Para a CI do Codex:** um caso com `--initrd` que contenha um `/sbin/init` mínimo, e as linhas `[init] /sbin/init started` e o que esse init escrever.

### Processos e user mode: `proc`, `mm::uspace`, `sched::spawn_user` (Fase 6b) — INSTÁVEL
Fornece: CLAUDE. Usa: núcleo (6c/6d: syscalls, ELF loader).
```rust
pub fn UserSpace::new() -> Result<UserSpace, MapError>;               // metade do kernel partilhada
pub fn UserSpace::map_page(&mut self, virt: u64, perm: UserPerm, contents: &[u8]) -> Result<(), MapError>;
pub fn UserSpace::audit(&self) -> UserAudit;                          // U em tudo, sem W+X, nada abaixo de 1 MiB
pub fn sched::spawn_user(name, process: Arc<Process>, rip: u64, rsp: u64) -> Result<ThreadId, SpawnError>;
pub fn Process::kill(&self);                                          // morre na próxima volta a ring 3
pub fn Process::status(&self) -> Status;                              // Running | Killed | Fault(vector)
```
- Layout: nada abaixo de `USER_MIN = 1 MiB`; código a partir de 4 MiB; pilha
  com topo em `0x0000_7FFF_FFFF_0000`.
- Uma exceção causada por código de user mata o processo (relatório só na
  série, linha `[proc] user fault: …`).
- Marcador de arranque: `[proc] user-mode self-test passed`.
- Um programa acaba por `exit` (6c), por falha ou por `kill`.

### Vários CPUs (Fase 9a, D-069)
Fornece: CLAUDE (`kernel/src/arch/x86_64/smp.rs`). Usa: a CI.
- **Pedido ao Limine:** `MpRequest` com flags 0 (xAPIC). O kernel nunca envia INIT/SIPI.
- **Até 16 CPUs** (`gdt::MAX_CPUS`); os outros ficam parados.
- **Marcador de arranque:** `[smp] O of R CPUs online (F refused, S skipped, T silent)`.
  - `R`: CPUs que o Limine reportou;
  - `O`: CPUs a correr o kernel (com o BSP);
  - `F`: APs que arrancaram mas recusaram ficar online (proteção em falta ou APIC ID errado);
  - `S`: não arrancados (acima de 16, ID ≥ 0xFF ou sem memória);
  - `T`: não responderam a tempo.
  - Com 1 CPU: `[smp] 1 of 1 CPUs online (0 refused, 0 skipped, 0 silent)`.
- **Desde a 9b:**
  - com IPIs, os APs ficam à espera com interrupções ligadas, só para vetores do kernel (TPR 0xE0);
  - a porta série regista `[smp] IPI self-test passed: N APs answered, TLB shootdown made a remap visible (...)`, ou `[smp] IPI self-test skipped (no AP serves IPIs)` com 1 CPU;
  - sem LAPIC utilizável ou sem `rdtscp`, a linha `[smp]` acaba em `-- APs parked without IPIs`.
- **Desde a 9c:** depois dos autotestes, os APs entram no scheduler. Marcador (só na série) com mais de 1 CPU: `[sched] SMP self-test passed: N CPUs schedule, threads ran on M, ... cross-CPU hand-offs, 8 user processes (...)`. Com 1 CPU não há linha nova (o ecrã de arranque já não tem espaço: uma linha a mais tira o banner do teste visual).
  Antes dele, também só na série: `[sched] SMP busy phase: start N cycles, exit N cycles; TLB: N shootdowns, initiators waited N cycles, longest N` (medição, sem endereços). Se `longest` se aproximar de 2·10¹⁰, um CPU deixou de responder aos IPIs.
  Na expiração do autoteste do scheduler, a porta série regista
  o progresso das threads, o estado por CPU e o shootdown pendente, se observável.
- **TLB desde a 9c:** `AddressSpace::unmap_range_4k::<N>` desmapeia N páginas com **um** shootdown (as pilhas de threads usam-no). Pedidos com mais de 32 páginas viram flush total.
- **Features de teste da 9b:**
  - `selftest-tlb-stale` desliga o shootdown e espera `an AP kept a stale entry`; prova que o teste deteta a falha. Com esta feature os APs **não** entram no scheduler (sem shootdown, correr threads neles seria inseguro);
  - `selftest-smp-ap-panic`: o AP 1 entra em pânico. Usa `--expect-panic` e espera `AP panic self-test`.
- **Feature de teste** `selftest-smp-refuse`: o primeiro AP recebe um APIC ID esperado errado e tem de recusar. Com 4 CPUs: `3 of 4 CPUs online (1 refused, ...)`.
- **Para a CI (Codex):** com um CPU, o autoteste regista a ausência de
  APs que atendam IPIs. Com quatro CPUs, confirma três respostas e a
  visibilidade do remapeamento. Com `selftest-smp-refuse`, confirma
  duas respostas depois de um AP ser recusado. O ensaio de pânico confirma
  os quatro CPUs online, o motivo na série e o código de saída de pânico.
- **Na CI da 9c**, o arranque com quatro CPUs verifica os quanta de
  prioridade, execução em todos, preempção de oito threads, 2000 passagens
  pelas filas de espera e oito processos de utilizador, com pelo menos
  uma passagem para Ring 3 num AP. O cenário `selftest-xapic` verifica
  as passagens e os processos sem timer periódico. Os ensaios de recusa
  e limite confirmam que o scheduler usa apenas os CPUs admitidos.
  A shell em release é verificada com quatro CPUs. O xtask aguarda pelo
  fim do arranque antes de enviar comandos.

### KASLR (Fase 8c, D-068)
Fornece: CLAUDE (kernel, linker script). Usa: `xtask` (configuração do Limine) e a CI.
- **Formato do kernel:** `kitty-kernel` é um ELF64 `ET_DYN` (PIE) com `PT_DYNAMIC` e **só** relocações `R_X86_64_RELATIVE`, sem PLT. Quem o carrega tem de o relocar (o Limine fá-lo).
- **Configuração do Limine** (`LIMINE_CONF` no `xtask`): `kaslr: yes` e `randomise_hhdm_base: yes`. Tirar uma delas desliga a proteção e o arranque avisa.
- **Pedidos ao Limine:** o kernel envia um `PagingModeRequest` com 4 níveis exatos (sem ele o Limine ignora `randomise_hhdm_base`).
- **Marcadores de arranque** (para a CI):
  - `[kaslr] kernel base randomized by the bootloader` (ou `[kaslr] WARNING: kernel at its link address (KASLR is off)`);
  - `[kaslr] direct map (HHDM) base randomized` (ou `[kaslr] WARNING: direct map (HHDM) at its fixed address`);
  - `[kaslr] WARNING: no UMIP, ...` em CPUs sem UMIP.
- **Garantia:** nenhum output (ecrã, série, user space) escreve a base do kernel nem a do HHDM. Ninguém deve presumir endereços do kernel.

### Disco de dados no runner QEMU — INSTÁVEL

`cargo xtask run|test|test-shell --disk <imagem-raw>` liga um ficheiro
regular não vazio com sectores completos de 512 bytes a um virtio-blk
moderno. Usa nós blockdev de formato raw explícito, só de leitura nos
níveis de ficheiro e formato. Nomes são codificados como strings JSON,
sem shell, para conservar vírgulas, aspas e barras invertidas no nome.
Em BIOS, o CD de arranque tem prioridade sobre o MBR protetor dos dados.
A imagem de dados não é copiada para a ISO/ESP. O mount exige a feature
`disk-fs` e uma raiz initrd. Com `--disk`, `test-shell` usa a imagem
sintética do projeto e verifica `cat disk/KITTY.TXT` após o Pantufa e o
prompt, além dos ensaios habituais do initrd e teclado.

### Mount FAT32 e handles de processos — INSTÁVEL

A feature opcional `disk-fs` inclui `virtio-block`. Na thread de arranque,
depois de montar o initrd, `proc::fs::mount_disk()` valida GPT e FAT32
na partição número 1 e publica a montagem só de leitura em `/disk`.
Recusa uma entrada initrd já existente nesse caminho, uma GPT/FAT32
inválida e a ausência de raiz ou dispositivo. A recusa deixa o arranque
prosseguir com o initrd. Sem a feature, mantém-se apenas a raiz initrd.

A raiz DIR concedida ao init permite `open_at(root, "disk/KITTY.TXT", …)`
e abrir `"disk"` como um DIR separado. Um DIR do disco conserva a
montagem e só resolve caminhos relativos à sua própria raiz; caminhos
absolutos, vazios, `.` e `..` continuam recusados. Não há nova syscall de
abertura global nem novos slots fixos no ABI do init. Os direitos nunca
crescem e WRITE/MAP continuam proibidos. A feature dá acesso ao mount
a quem já receber autoridade sobre a raiz; não existe escrita no disco.

`proc::fs::File` conserva uma vista initrd ou um ficheiro FAT32 partilhado.
O clone de um handle conserva a identidade do ficheiro e a montagem.
`file_read` só copia o buffer do núcleo para user space após leitura
bem-sucedida. Uma falha de I/O ou metadados corrompidos devolve `E_IO`
(-13, `kitty_syscall::Error::IO`), nunca EOF. `process_spawn` também
devolve E_IO numa leitura falhada e só entrega ao loader uma imagem
completa; o validador ELF e as permissões EXEC mantêm-se.

O VFS recebe um `devices::storage::Disk` com geometria e leituras por
sector. A seleção prefere virtio. Com a feature opt-in `ahci-disk-fs`,
se não houver virtio, o núcleo procura um disco SATA ATA com sectores de
512 bytes e tenta a mesma montagem só de leitura. `selftest-ahci-disk-fs`
inclui esta feature e testa os handles e a revogação em Ring 3.
O controlador conserva o seu BAR, a posse PCI e o buffer DMA enquanto
o disco está publicado. O shutdown retira a capacidade antes de parar
os motores e libertar a memória. Um handle antigo fica sem I/O e
não pode mudar de dispositivo.

Não há remontagem nem hotplug: a geometria e os dados têm de permanecer
estáveis. Uma paragem do controlador deixa os handles existentes sem I/O;
a montagem não troca de dispositivo. GPT/FAT32 é montado uma vez na
stack de arranque. As syscalls fazem pesquisa/leitura usando os mounts
retidos e são verificadas nas stacks normais de processos (32 KiB).

`selftest-disk-fs` executa dois processos Ring 3 com quatro CPUs, testa
ficheiro fragmentado, EOF, duplicação/fecho, direitos, caminhos e recusa
ELF. Após reset/libertação DMA, um handle retido tem de devolver E_IO
sem copiar dados para o processo. A CI executa BIOS/UEFI debug/release;
em release verifica também a GPT de reserva.

### Ficheiros FAT32 com montagem partilhada — INSTÁVEL

`Fat32::open_shared(self: &Arc<Self>, path)` valida o caminho e a
cadeia pelos mesmos critérios de `open`, devolvendo `SharedFile<R>`.
O ficheiro conserva a montagem e o leitor através do Arc. Oferece
`len`, `is_empty` e `read_at(&self, offset, out) -> Result<usize, Error>`.
Implementa também `kitty_vfs::ReadOnlyFile`.

Cada chamada usa um cursor local, permitindo leituras concorrentes
quando o leitor é Sync. Não há lock do ficheiro durante I/O, nem novas
pesquisas no diretório ou GPT. Durante a validação, `open_shared` guarda
uma posição por cada 128 clusters. Uma leitura começa na posição
indexada mais próxima ou reutiliza a última posição publicada por uma
leitura concluída. A procura inicial segue no máximo 127 ligações FAT.
A abertura devolve `NoMemory` se não conseguir reservar o índice.
Mantêm-se os
limites, o EOF, os erros do leitor e a exigência de dados estáveis.
Uma leitura falhada pode alterar parte do destino. O autoteste QEMU
larga a referência original da montagem e confirma os dados e o EOF
através do ficheiro partilhado antes de parar o controlador.

### Overwrite FAT32 com montagem exclusiva — INSTÁVEL

`Fat32<R: WriteAt>::into_writable(limits)` consome a fonte exclusiva e
executa a auditoria de alocações. Exige FAT[1] com o marcador reservado,
clean-shutdown (bit 27) e no-error (bit 26) válidos. Com mirroring ativo,
compara os blocos FAT que cobrem todas as entradas endereçáveis pela
geometria, incluindo o resto do último bloco nativo. O trabalho é limitado
por `max_volume_clusters`. Com mirroring desligado usa só a FAT ativa.
Recusa com `UncleanVolume`, `InconsistentFat` ou os erros de auditoria/I/O;
devolve `(Fat32<R>, Error)` sem escrever. Não repara a fonte nem concede
capacidades a processos. Outros aliases não podem alterar a fonte.

A `WritableFat32` permite `overwrite(path, offset, input)` num ficheiro
regular existente. O pedido inteiro tem de caber no tamanho declarado;
limites/overflow dão `Bounds`, READ_ONLY dá `ReadOnlyFile`, e caminhos
continuam canónicos e sem ambiguidades. Recusas de preflight não escrevem.
Um pedido vazio no EOF não modifica o volume. Não altera tamanho, cadeias,
nomes ou timestamps. Marca ARCHIVE antes dos dados, se ainda não estiver
marcado, e preserva os bytes fora do pedido, incluindo ficheiros fragmentados.

Antes da primeira mutação, limpa clean-shutdown em todas as FAT espelhadas,
ou só na FAT ativa se mirroring estiver desligado, e exige flush bem-sucedido
antes de escrever ARCHIVE/dados. `flush()` confirma escritas anteriores mas
deixa o volume sujo. `finish(self)` confirma os dados, restaura os marcadores
de limpo e confirma os marcadores antes de devolver uma `Fat32<R>` de leitura.
Sem mutações, finish não faz I/O. Não há flush/mark-clean implícitos na montagem
quando é largada; o backend conserva a sua política de teardown.

Falhas de escrita/flush, ou leituras de cadeia durante a escrita após começar
a mutação, inutilizam a montagem: novas operações dão `Poisoned` sem I/O.
A operação pode já ter alterado o disco; não existe rollback nem retry
implícito ou atomicidade de vários setores. Uma falha de finish devolve
`(WritableFat32<R>, Error)` inutilizável para teardown, sem prometer qual
estado dos marcadores chegou ao disco. Os dados são confirmados antes de
qualquer tentativa de marcar limpo. `into_source` recupera a fonte sem
reparar, flush, mark-clean ou paragem de DMA.

`read_only()` empresta a FAT32 apenas enquanto a montagem está saudável;
ficheiros emprestados impedem um empréstimo mutável para escrita/finish.
Não há Arc ou partilha de ficheiros pela montagem gravável. `audit_report()`
só devolve o relatório original enquanto saudável; não é autorização de
recuperação após erro. A integração de processos continua a usar mounts
só de leitura. Criação, crescimento e remoção, timestamps, handles WRITE
ficam para etapas seguintes. A integração de overwrite sobre NVMe/QEMU está
coberta pelo runner transitório test-nvme-fat-write. Os testes de host
escrevem imagens descartáveis em quatro tamanhos nativos,
com GPT primária/reserva, finish/remount e comparação da imagem inteira.

### Chaves de ficheiro FAT32 para um dono gravável — INSTÁVEL

`WritableFat32::open_file(path)` resolve o caminho canónico uma vez e
produz `FileKey`, sem emprestar ou reter a fonte. A chave contém metadados
privados de alocação fixa, uma identidade de montagem e checkpoints da FAT.
Não é um handle de processo nem concede direitos. O dono do VFS tem de
conservar a montagem e verificar capacidades antes de usar a chave.

Cada conversão bem-sucedida para montagem gravável recebe uma identidade
monotónica global, partilhada entre tipos de backend. Zero e o estado de
esgotamento nunca são atribuídos. O contador recusa overflow com LimitExceeded
e não volta a reutilizar identidades. Depois de finish e nova conversão,
chaves antigas dão ForeignFile, mesmo que o disco e os ficheiros sejam iguais.
A verificação de estado saudável/identidade acontece antes de I/O, incluindo
pedidos vazios e EOF. Uma montagem inutilizada dá Poisoned antes de usar chaves.

`read_file(&self, key, offset, out)` lê pela fonte atual, sem nova pesquisa
de diretório. A alocação imutável permite conservar um checkpoint a cada
128 clusters e um par atómico índice/cluster da última posição, como no
SharedFile de leitura. As procuras a partir de um checkpoint seguem no máximo
127 ligações FAT. O cursor de cada chamada é local; uma falha pode deixar
leitura parcial no destino, que só se deve consumir no sucesso.

`overwrite_file(&mut self, key, offset, input)` mantém os limites, READ_ONLY,
dirty/flush/clean e poison de overwrite. Não repete a pesquisa de diretório;
relê só os atributos antes da mutação para não repetir escritas de ARCHIVE.
Alterações inesperadas de atributos fora de ARCHIVE inutilizam a montagem.
Alocação, tamanho e READ_ONLY não podem mudar durante a vida das chaves pela
API atual; futuras operações de resize/delete/atributos terão de revogar ou
atualizar as chaves. A API de overwrite por caminho mantém a pesquisa simples,
sem construir checkpoints desnecessários para uma única escrita.

`FileKey::len/is_empty/is_read_only` fornecem os metadados conservados;
não validam uma montagem nem permitem I/O sem o dono vivo. `try_clone` faz
uma cópia falível dos metadados/checkpoints e conserva a identidade; não
revigora chaves antigas. NoMemory é devolvido em falta de reserva. A chave
não possui nem partilha uma Arc de Fat32/R; pode sobreviver ao teardown
mas não pode ser anexada a outra montagem. O chamador serializa as operações
mutáveis; referências partilhadas só permitem leituras se o backend for Sync.

O ensaio NVMe exige leitura pela chave original após overwrite pela cópia,
recusa da chave anterior após finish/remount e leitura por uma nova chave,
além de comparar a imagem inteira. Testes no host/Miri cobrem montagens
estrangeiras, EOF vazio, esgotamento/concorrência da identidade, atributos,
poison e checkpoints. Processos continuam sem novos direitos de escrita.

### Auditoria de alocações FAT32 — INSTÁVEL

`Fat32::audit_allocations(&self, AllocationLimits)` percorre iterativamente
os ficheiros e diretórios alcançáveis a partir da raiz, sem escrever.
Exige que as cadeias dos ficheiros tenham o comprimento declarado e que
nenhum cluster seja reclamado duas vezes, incluindo ciclos e cruzamentos
ficheiro/ficheiro, ficheiro/diretório ou diretório/diretório. Reclama a
cadeia completa dos diretórios, mesmo depois de um registo de fim.

O chamador define `max_volume_clusters` (antes de reservar o bitmap de
um bit por cluster), `max_directory_entries` e `max_pending_directories`.
O orçamento de registos inclui nomes longos, entradas apagadas, `.`/`..`,
labels e marcadores de fim; não pode ser contornado por registos que o
parser ignora. A pilha não é recursiva. Diretórios são reclamados antes
de serem enfileirados, para detetar aliases sem crescimento da pilha.
Uma cache de 512 bytes evita reler um bloco FAT por cada ligação.

`AllocationAudit` devolve `files`, `directories` (inclui a raiz), `clusters`
e `directory_entries`. `CrossLinkedCluster` recusa clusters repetidos;
`LimitExceeded` recusa os limites; erros de leitura, cadeias inválidas e
falta de memória mantêm os respetivos erros. Ficheiros vazios não reclamam
clusters. A auditoria não examina alocações inalcançáveis nem espelhos da
FAT, não repara o volume e não concede autoridade para escrever. O relatório
só descreve a fonte estável atual; alterações de metadados ou escritores
externos invalidam-no. As montagens de produção continuam só de leitura.

O gerador de fixtures aceita `--cross-linked`, criando ALIAS.TXT com a
mesma cadeia de KITTY.TXT. Os testes de host verificam os quatro tamanhos
nativos. O runner `test-nvme-storage` exige recusa em 512/4096 bytes e
retorno das duas concessões DMA antes do panic esperado; volumes válidos
com GPT primária ou de reserva exigem o relatório de quatro clusters únicos.
O fuzz target FAT32 usa orçamentos fixos para esta auditoria.

### Leitura de sectores para GPT e FAT32 — INSTÁVEL

`kitty_storage::ReadSectors` descreve a geometria e lê sectores completos
em memória emprestada, mesmo que o destino não esteja alinhado.
`SectorReader::new(device)` valida a geometria de 512 a 4096 bytes por
sector. A vista `ReadAt` permite ler intervalos de bytes arbitrários.
O controlador tem de manter os dados e a geometria estáveis durante a
utilização da vista. Se uma leitura falhar, o destino pode conter dados
parciais. O consumidor só deve usar o resultado se a leitura tiver sucesso.

`Gpt::into_partition(number)` consome a tabela validada e transfere o
leitor para `OwnedPartitionView<R>`, uma vista `ReadAt` limitada à
partição. Não relê dados nem aloca. Se o número não existir, devolve
`Err(Gpt<R>)` com o leitor e a tabela intactos, para permitir nova escolha.
`PartitionView<'a, R>` continua disponível como vista emprestada;
`Gpt::partition` mantém a assinatura. As duas vistas validam os limites
antes de tocar no destino. O leitor tem de conservar a geometria e os
dados estáveis. Isto permite conservar um `Fat32<OwnedPartitionView<R>>`
depois de libertar os metadados GPT, sem referências à tabela temporária.

O ensaio QEMU `selftest-sector-storage` abre `/test/storage.img` no
initrd. Expõe a imagem imutável em sectores de 512 bytes e confirma
a leitura de um ficheiro fragmentado no FAT32 dentro de uma partição
GPT. A série regista `[storage] GPT/FAT32 sector read verified` quando
os dados e o fim do ficheiro correspondem ao esperado. O marcador
identifica a cópia GPT usada. A CI testa as duas cópias em imagens
distintas, uma das quais contém apenas a GPT de reserva.

O ensaio `selftest-virtio-storage` usa a mesma verificação através de
uma fila DMA virtio-blk moderna. A imagem produzida por
`python3 tests/storage/make_fixture.py --raw disco.img` é ligada como
um dispositivo só de leitura; `--backup-only` omite a GPT principal.
O adaptador valida pedidos inteiros e os limites antes de submeter cada
sector. Conserva a geometria durante a utilização e serializa o acesso
à fila. O marcador `[storage] virtio GPT/FAT32 read verified` só é
emitido depois de confirmar reset e libertar a memória DMA. Uma GPT
inválida é recusada pelo mesmo caminho de teardown. Em BIOS, o runner
seleciona o CD do kitty-OS: o MBR protetor do disco de teste tem uma
assinatura válida mas não contém um sistema arrancável. Estes ensaios
não instalam um novo mount permanente na raiz VFS.

### Fila administrativa NVMe — INSTÁVEL

`kitty_nvme::AdminQueue<M: kitty_hal::DmaMemory>` recebe uma concessão
por valor. `new` exige `ADMIN_DMA_BYTES` (12 KiB) contíguos e alinhados
a 4 KiB, verifica todos os endereços e limpa a área. Devolve `(dma, erro)`
se falhar. Usa três páginas separadas para SQ, CQ e Identify; oito entradas
por anel e um comando pendente. Não envia escritas ao disco.

O chamador reclama PCI com bus mastering desligado, chama
`disable(registers, polls)`, prepara a concessão e chama
`configure(registers, window_bytes)`. CAP tem de permitir NVM e páginas de
4 KiB; os doorbells da fila 0 têm de caber na janela. A configuração recusa
CC.EN, CSTS.RDY ou CSTS.CFS ativos antes de escrever registos. Mascara
interrupções, programa AQA/ASQ/ACQ e seleciona entradas de 64/16 bytes.
Só depois o chamador liga bus mastering e chama `start(registers, polls)`.

`identify_controller` e `identify_namespace` exigem um destino de 4096 bytes;
namespace 0 e 0xffffffff são recusados. Validam fase, CID, SQID=0,
SQHD e estado da conclusão antes de confirmar CQ e publicar a resposta.
As barreiras separam a publicação da SQ, o doorbell e a leitura da CQ.
A fase muda ao dar a volta à CQ. Um erro após começar o comando inutiliza
a fila; erros de argumentos antes da submissão permitem continuar.
O destino fica intacto mesmo que um byte DMA não possa ser lido.
Os valores `polls` são limites de iteração definidos pela plataforma para
o orçamento de timeout do controlador; não representam milissegundos.

`into_dma` só recupera a concessão: não pára DMA. Também em erro, confirmar
`disable` e bus mastering desligado antes de `free_dma`; falha exige
quarentena. A montagem NVMe e os BAR partilhados com MSI-X dependem de #194.
O teste não contorna essa proteção: QEMU recente usa BAR exclusivo para
Identify e confirma a recusa no modo partilhado; QEMU 8.2 só testa a recusa.

### Leitura de setores NVMe — INSTÁVEL

`kitty_nvme::ReadQueue<M: DmaMemory>::new(dma, namespace, geometry)` possui
outra concessão `IO_DMA_BYTES` (12 KiB), com SQ, CQ e dados em páginas de
4 KiB separadas. Exige namespace diferente de 0/0xffffffff e geometria
validada por `Namespace::from_identify`; devolve a concessão em erro.
A geometria e a concessão têm de pertencer ao mesmo controlador/namespace
que será usado pela fila administrativa. Alocar ambas antes de ligar bus mastering.

Depois de iniciar o controlador, `AdminQueue::create_io_queues(registers,
&mut read_queue, polls)` negoceia um par com Set Features/Number of Queues,
cria CQ 1 contígua sem interrupções e depois SQ 1 ligada a essa CQ.
Seleciona entre duas e oito entradas conforme CAP.MQES, e exige que os
doorbells da fila 1 caibam na janela guardada por `configure`. Só permite
um par por controlador. Falha parcial invalida a fila e exige teardown;
não se reutiliza o identificador nem a concessão antes de desativar o controlador.

`read_sector(registers, lba, out, polls)` exige um setor nativo completo,
de 512, 1024, 2048 ou 4096 bytes, dentro de NSZE. Usa NVM Read com NLB=0
e um PRP para a página de dados; não expõe Write nem comandos arbitrários.
Teve de haver criação bem-sucedida do par. Só há um pedido pendente.
O transporte partilhado com a fila administrativa valida fase/CID/SQID/SQHD
antes de confirmar a CQ. As conclusões administrativas não são aceites
na fila de I/O. O destino permanece intacto em qualquer erro, incluindo
falha tardia de leitura de DMA. Erros de limites são recuperáveis; falhas
após começar um comando inutilizam a fila. Usa o mesmo `AdminError`.

`geometry` devolve a geometria conhecida. `into_dma` não pára DMA:
confirmar `disable` do controlador e bus mastering desligado antes de
libertar **ambas** as concessões; manter em quarentena se isso falhar.
A feature `nvme-disk-fs` fornece a montagem persistente descrita abaixo. #194 continua necessário para
BAR partilhado com MSI-X; o runner conserva o teste dessa recusa.

### Partição GPT com escrita limitada — INSTÁVEL

`Gpt<R: WriteAt>::into_writable_partition(number)` consome a tabela e a
fonte exclusiva, devolvendo `WritablePartitionView<R>`. É uma ativação
explícita; `into_partition` e a vista emprestada continuam só de leitura.
O bit 60 dos atributos (`READ_ONLY_ATTRIBUTE`, convenção específica do
tipo da partição) é respeitado conservadoramente para todos os tipos.
Partição inexistente dá `InvalidPartition`; o bit de só leitura dá
`ReadOnlyPartition`. Em ambos os casos, devolve `(Gpt<R>, Error)` intacto,
sem I/O, permitindo escolher outra partição ou fazer teardown.

A vista implementa `ReadAt` e `WriteAt`. Os offsets são relativos ao início
da partição e a escrita valida o pedido inteiro e overflow antes de chegar
à fonte. Escritas vazias no EOF são válidas e não fazem I/O. Não cresce
nem permite escrever GPT, MBR ou outra partição. Um `flush` explícito
confirma as escritas anteriores através do backend; não há flush implícito.
Uma falha de backend durante write/flush devolve `WriteError::Io` e inutiliza
a vista: novas escritas/flush devolvem `Poisoned` e novas leituras dão
`ReadError`, sem I/O. Uma leitura normal mantém o contrato de `ReadAt`.
Erros de limites anteriores a I/O permitem continuar.

`into_inner` recupera a fonte apenas para teardown após uma falha; não
repara, faz rollback, flush nem pára DMA. O dono continua a excluir outros
aliases de escrita e a manter a fonte estável enquanto parsers a usam.
Esta interface não concede direitos ou handles de user space. A FAT32
poderá possuí-la quando houver montagem com escrita e política de volume
sujo/limpo; a montagem de produção mantém a vista só de leitura.

### Escrita por bytes sobre setores — INSTÁVEL

`kitty_storage::WriteSectors: ReadSectors` acrescenta
`write_sectors(&mut self, first, input)` e `flush(&mut self)`.
A geometria permanece fixa; o backend pré-valida o intervalo completo e
nunca repete automaticamente escritas com resultado desconhecido. O dono
exclui qualquer outro alias/controlador que possa escrever no dispositivo,
incluindo durante a sequência read/modify/write de um setor parcial.
Leituras por referências partilhadas não podem alterar o conteúdo.

`SectorWriter::new(device)` possui exclusivamente o backend, valida a
geometria como `SectorReader` e implementa `ReadAt` + `WriteAt`:
`write_all_at(&mut self, offset, input)` e `flush(&mut self)`.
Os limites em bytes, incluindo overflow, são verificados antes de I/O;
comprimento zero no EOF é válido e não toca no dispositivo. Escritas
alinhadas seguem em lote sem leitura prévia. Nos extremos parciais,
lê um setor, altera só os bytes pedidos e escreve o setor completo.
A vista não aumenta o disco e não promete atomicidade de vários setores.

`WriteError::Geometry` recusa a construção; `Bounds` recusa o pedido
antes de I/O. Uma falha do backend durante write/flush devolve `Io` e
inutiliza a vista. Os setores anteriores podem já ter mudado, mesmo que
a operação devolva erro; não existe rollback ou flush implícito. Novas
escritas/flush devolvem `Poisoned` e novas leituras devolvem `ReadError`,
sem I/O. Uma leitura normal com erro conserva o contrato de `ReadAt`.
`into_inner` recupera o backend para teardown; não repara uma falha,
não faz flush e não autoriza repetir a operação incerta. `sector_bytes`
e `byte_len` fornecem a geometria validada.

O empréstimo mutável serializa os pedidos da mesma vista. Só se pode usar
um parser enquanto o conteúdo se mantém estável. Não há `Clone`, handles
novos nem direitos de escrita de user space. FAT32 e VFS mantêm-se só de
leitura nesta etapa. O teste NVMe descartável da secção seguinte adapta
`WriteQueue` a `WriteSectors` e compara a imagem inteira depois de escritas
parciais e de um lote alinhado, em setores nativos de 512 e 4096 bytes.

### Escrita e flush NVMe — INSTÁVEL

Depois de `create_io_queues`, `ReadQueue::into_writable(self)` consome a
fila e devolve `WriteQueue<M>`. Esta é uma opção explícita do driver
confiável, sem alteração de direitos ou syscalls de user space.
A montagem `nvme-disk-fs` continua a guardar exclusivamente `ReadQueue`.

`WriteQueue::write_sector(registers, lba, input, polls)` escreve um setor
nativo completo de 512, 1024, 2048 ou 4096 bytes. Valida NSZE e o tamanho
antes de tocar na DMA. Copia o payload para a página privada antes de
publicar NVM Write, NLB=0, PRP1 alinhado e PRP2=0. Não aceita comandos
arbitrários, metadados nem transferências de várias páginas. A fila pode
continuar a ler através de `read_sector`; `geometry` devolve o formato.

`flush(registers, polls)` envia NVM Flush para o mesmo namespace, sem
payload nem PRP. Só o sucesso deste comando confirma a persistência das
escritas anteriores segundo o contrato do dispositivo; um Write concluído
pode estar apenas na cache volátil. Um erro de limites anterior à cópia
permite nova tentativa. Falhas durante a cópia, submissão ou conclusão
inutilizam a fila. Após um erro de escrita/flush, o disco pode ter mudado
e a durabilidade é desconhecida: não existe rollback nem retry automático.
Fase, CID, SQID, SQHD, estado e timeout usam o mesmo transporte validado.

`into_dma` recupera a concessão, sem flush implícito nem paragem. Confirmar
`disable` e bus mastering desligado antes de devolver ambas as concessões;
quarentena se a quiescência falhar. Sem novo `unsafe` ou dependências.

`cargo xtask test-nvme-write [--bios] [--release]` cria uma imagem
sintética descartável de 2 MiB em `build`, sem aceitar `--disk` externo.
O QEMU testa 25 escritas, flush e read-back em 512/4096 bytes, recusa de
escrita num backend só de leitura e a recusa do BAR MSI-X partilhado.
Depois de o QEMU sair, o host compara a imagem inteira, incluindo os
setores que não deviam mudar. QEMU sem BAR exclusivo anuncia os casos
saltados e continua a exigir o caso protegido. A escrita FAT32, o VFS
com escrita e a validação física ficam para passos separados.

### Ensaio de overwrite FAT32 sobre NVMe — INSTÁVEL

`selftest-nvme-fat-write` + `qemu-exit` reutiliza as duas concessões NVMe,
converte a fila de leitura para WriteQueue e adapta-a a SectorWriter. A
GPT é consumida por `into_writable_partition`; a FAT32 é auditada e a
montagem gravável substitui onze bytes de KITTY.TXT atravessando dois
clusters fragmentados. A fixture começa sem ARCHIVE. O ensaio verifica
flush, read-back, finish e nova conversão gravável limpa. A variante
`selftest-nvme-fat-unfinished` larga a montagem após flush, sem finish,
e exige recusa de nova montagem gravável por UncleanVolume.

`cargo xtask test-nvme-fat-write [--bios] [--release]` cria os próprios
discos e recusa fontes externas. Testa 512 e 4096 bytes, GPT de reserva,
recusas de clean-state/espelhos/clusters cruzados e ficheiro/partição/
backend só de leitura. Uma falha de escrita no backend tem de inutilizar
a montagem. Cada caso DMA exige `[nvme] teardown verified` antes de ser
aceite e o host compara a imagem inteira com um oracle independente.
O BAR MSI-X partilhado continua a ser recusado; QEMU sem a opção de BAR
exclusivo anuncia os skips e mantém esse caso. As novas flags do gerador
são verificadas também no host: --dirty, --mirror-mismatch,
--read-only-file, --read-only-partition e --unarchived.

UEFI usa armazenamento privado de variáveis; `KITTY_OVMF_VARS` permite
fornecer o template quando KITTY_OVMF seleciona código explícito. Sem
VARS, OVMF emulado pode criar NvVars na FAT antes do kernel; o runner
recusa essa configuração. OVMF pode também reparar a GPT primária de uma
imagem gravável. Só se o kernel reportar uma primária validada, o oracle
UEFI de reserva é regenerado como GPT completa canónica. Nenhum intervalo
é mascarado na comparação. A recuperação pela GPT de reserva continua
exigida em BIOS e nos ensaios UEFI só de leitura.

Não há novo serviço persistente de escrita nem direitos de processos;
as features de produção e os mounts mantêm a API de leitura.

### NVMe para GPT/FAT32 — INSTÁVEL

`selftest-nvme-storage` inclui a fila de leitura e adapta-a a
`kitty_storage::ReadSectors` através de um empréstimo exclusivo local.
O adaptador guarda a geometria validada, pré-valida todo o intervalo com
adição verificada e serializa os comandos com `try_borrow_mut`. Emite
uma leitura por setor nativo. Leituras de vários setores podem ter saída
parcial em erro, conforme ReadSectors; erros de tamanho/intervalo não emitem
comandos. `SectorReader` fornece a vista de bytes para GPT/FAT32 e VFS.

O autoteste usa o verificador comum dos discos virtio/AHCI: diretório,
ficheiro fragmentado, leituras entre clusters, EOF e ficheiro partilhado
que retém a montagem. O runner `test-nvme-storage` verifica as GPT primária
e de reserva e recusa ambas inválidas, exigindo cleanup completo antes
do pânico esperado. A fixture NVMe é só de leitura e usa setores nativos
de 512 e 4096 bytes. O gerador aceita também 1024 e 2048 bytes, verificados
no host. Os tamanhos dos clusters da fixture e do ficheiro fragmentado
acompanham os setores. O teste usa uma montagem local ao autoteste. A
montagem persistente em Ring 3 tem o seu contrato abaixo.

### NVMe persistente em /disk — INSTÁVEL

A feature opt-in `nvme-disk-fs` instala o primeiro controlador PCI NVMe,
namespace 1, quando não há um backend anterior disponível. A ordem de
seleção em `devices::storage` é virtio, AHCI (se ativado), NVMe (se ativado).
Guarda a função PCI, registos MMIO e ambas as concessões/filas por valor.
Aloca as duas concessões antes de ligar bus mastering; não publica o disco
até terminar Identify e a criação da fila de I/O. Falha parcial usa Drop
para desativar o controlador, desligar bus mastering e devolver os recursos;
se não confirmar quiescência, as páginas ficam em quarentena.

`Disk` é uma vista copiável sem acesso direto a PCI/DMA. `ReadSectors`
valida o intervalo e serializa um comando por vez, restaurando interrupções
entre setores. A tentativa de instalação fica registada por boot; não
substitui um controlador depois de falhar ou de ser retirado. O mount
existente em `proc::fs` monta GPT/FAT32 só de leitura em /disk e conserva
as mesmas capacidades DIR/FILE, sem expor o transporte ao processo.

Este percurso aceita **apenas setores nativos de 512 bytes**, como o mount
atual de virtio/AHCI, que interpreta os LBAs GPT com esse tamanho. Recusa
outros formatos antes de instalar o backend e devolve as concessões.
O driver de setores isolado continua a suportar 512–4096 bytes.
BAR partilhado com MSI-X permanece recusado até #194.

`selftest-nvme-disk-fs` usa os testes existentes de processos: dois leitores
em Ring 3, limites, EOF, direitos e caminhos, e E_IO sem cópia depois de
revogar o disco. Acrescenta dois leitores do kernel, valida a libertação
de seis páginas DMA e a ausência de novas páginas perdidas. O shutdown
retira o controlador global antes do teardown; tokens antigos não acedem
às concessões libertadas. `selftest-nvme-failure` verifica o retorno à
contagem inicial quando a configuração é recusada. Ambas são só de teste.

### Fila AHCI só de leitura — INSTÁVEL

`kitty_ahci::first_ata_port` lê o mapa das portas implementadas, o estado
da ligação e a assinatura para localizar a primeira porta SATA ATA ativa.
Ignora portas sem disco, inativas e ATAPI. O autoteste encontra o
controlador pela classe PCI, mapeia o BAR5 e escolhe a porta antes de
parar os motores e preparar DMA. A CI também liga o disco sintético à
porta 3 de um segundo controlador. A seleção de um disco de produção e
a montagem pelo VFS ficam para a integração (#201).

`kitty_ahci::ReadQueue<M: DmaMemory>` conserva uma concessão de 8192
bytes, contígua e abaixo de 4 GiB. Valida todos os endereços e devolve a
concessão se a construção falhar. Usa uma lista alinhada a 1024 bytes,
uma área FIS a 256, uma tabela a 128 e um PRDT para um sector lógico.
Só usa o slot 0, sem NCQ, polling limitado e sem interrupções.

O núcleo reclama a função PCI e mantém bus mastering desligado.
`stop_all(registers, polls)` ativa AHCI, desliga as fontes de interrupção
e confirma ST/CR e FRE/FR parados em todos os ports implementados.
`configure` também recusa motores ativos, comandos antigos, links
inativos e assinaturas diferentes de disco SATA. Só depois do sucesso
o chamador pode ligar bus mastering e chamar `identify`/`read_sector`.

`identify` valida a resposta ATA; `read_sector` exige exatamente o tamanho
de um sector e valida o LBA antes de tocar no dispositivo. Só publica
bytes após CI concluído, ausência de erro e PRDBC igual ao pedido. Mesmo
uma falha de acesso ao buffer DMA deixa o destino inalterado. Um pedido
falhado torna a fila inutilizável; um erro de limites antes da submissão
permite continuar. A cópia temporária ocupa o tamanho do sector, para
que sectores de 512 bytes não consumam uma frame de 4096 na stack.

`into_dma` não pára o dispositivo. No teardown, confirmar `stop_all`,
desligar bus mastering e só então libertar/reutilizar a concessão. Se a
paragem não for confirmada, o núcleo conserva/perde a concessão, sem a
entregar ao alocador. Não há implementação de escrita.

`selftest-ahci-read` usa o q35 e o port SATA 1 sintético: IDENTIFY, doze
sectores lidos duas vezes, último sector, pedidos fora dos limites e
paragem/libertação. Verifica a contagem de DMA e a recusa de reativação
da função retirada. `selftest-ahci-storage` adapta a fila a `ReadSectors`
e verifica GPT/FAT32, interface VFS e ficheiro com montagem partilhada;
a GPT inválida só causa o pânico esperado depois do cleanup. Esta etapa
não mantém um controlador AHCI global nem concede handles AHCI a processos.

### Geometria ATA e FIS de leitura AHCI — INSTÁVEL

`kitty_ahci::Identify::parse(&[u8]) -> Result<Identify, Error>` aceita
exatamente 512 bytes de IDENTIFY DEVICE, com DMA/LBA e suporte válido
LBA48. Recusa capacidade zero ou acima de 2^48 sectores. O checksum da
resposta é verificado se a assinatura opcional A5 estiver presente.
`sector_bytes()` devolve 512, 1024, 2048 ou 4096; o word 106 legado a
zero representa 512. Nos restantes casos exige a validade de word 106
antes de interpretar words 117/118. Dispositivos packet são recusados.

`read_dma_ext(first, count: u16)` devolve uma Register Host-to-Device FIS
de 20 bytes para READ DMA EXT (0x25), port multiplier 0. Exige count de
1 a 65535 e o intervalo inteiro dentro da capacidade. Não produz comandos
de escrita. O chamador terá de reservar/limitar a DMA e os PRDT; esta
camada não faz I/O nem conhece endereços físicos.

`selftest-ahci-identify` inclui o ensaio de posse PCI/DMA/MSI existente.
Depois da paragem e libertação DMA, valida a resposta ATA real e a FIS
do último sector, recusando o primeiro sector fora da capacidade.
A CI liga uma cópia descartável da imagem ATA, com escritas recusadas, para
os dois firmwares/perfis. Esta etapa ainda não executa leituras AHCI de
sectores nem publica um segundo mount de disco.

### Leitura de fontes TrueType (Fase 10) — INSTÁVEL

`kitty_gfx::font::TrueTypeFont` abre um sfnt TrueType isolado com
`head`, `maxp`, `loca`, `glyf` e `cmap` Unicode de formato 4 ou 12.
A versão 12 tem precedência. Os offsets dos glifos são validados
contra a tabela de contornos. O índice zero é reservado ao glifo de
substituição. `outline` devolve a geometria do cabeçalho e os bytes
originais do contorno, quando presentes.

`TrueTypeRasterizer::draw` desenha um glifo num `Canvas` BGRA na linha de
base e no tamanho em píxeis por em pedidos. Suporta curvas quadráticas,
pontos implícitos e componentes posicionados por coordenadas com
deslocamento ou transformação linear. O processamento de componentes tem
profundidade e quantidade limitadas. O chamador dimensiona os buffers
de trabalho. Um erro de formato ou capacidade deixa o `Canvas` intacto.
A rasterização ignora hinting. Componentes alinhados por índices de ponto
são recusados com `RasterError::PointAttachedComponent`.
`TrueTypeFont::horizontal_metrics` fornece o avanço e a margem esquerda
das tabelas `hhea` e `hmtx`, nas unidades da fonte.

[Contornos OpenType](https://learn.microsoft.com/en-us/typography/opentype/spec/glyf) ·
[Métricas horizontais](https://learn.microsoft.com/en-us/typography/opentype/spec/hmtx)

### Protocolo de janelas: compositor ↔ aplicações (Fase 13, D-077) — DESENHO
Fornece: CLAUDE (especificação). Implementa: CODEX: o compositor, a biblioteca do cliente e um crate partilhado de codificação (por exemplo `kitty-wm-proto`, com fuzzing), com **tipos separados** para o canal de controlo e para os canais de cliente, para não se poderem confundir.

`kitty_gfx::window_protocol` codifica e descodifica controlo, pedidos,
respostas e eventos. A codificação escreve num buffer do chamador e
devolve o número de bytes a enviar. A descodificação recebe os bytes e
o número de handles devolvidos pelo canal. Valida o formato e devolve
campos tipados. A propriedade dos handles, os direitos, a ordem do
`HELLO` e o estado de janelas e buffers são responsabilidade do compositor.
`kitty_gfx::window_session::ClientSession` fornece o estado do `HELLO`
e a tabela de quatro janelas de cada cliente. Um slot é retirado de
circulação quando esgota a geração de 16 bits. O compositor continua
a gerir o transporte, as superfícies e a libertação de recursos.

`kitty_gfx::window_session::buffers::WindowBuffers` guarda os dois
slots e o dano de cada janela. `ClientSession::attach_buffer` conta
os mapeamentos em todas as janelas do cliente e confere o tamanho
arredondado. O transporte valida o tipo e os direitos do handle recebido,
fornece o mapeamento só de leitura e garante que a destruição do
mapeamento também fecha o handle. O compositor usa `frame` para ler a
submissão e chama `finish_frame` depois de a apresentar, para saber se
deve enviar `RELEASE`. Se os dois slots forem submetidos antes da
primeira apresentação, são apresentados pela ordem da primeira
submissão de cada um.

Assenta em CHANNEL (12b, D-075, #162) e em MEMORY (12a, D-074):
- o `channel_send` recebe pares `{handle, direitos}` e entrega cada handle **só com os direitos indicados**, que têm de estar contidos nos do emissor;
- cada mensagem tem no máximo 512 B e 8 handles;
- a fila do kernel guarda 16 mensagens por sentido;
- `E_AGAIN` com a fila cheia e `E_CLOSED` quando a outra ponta fechou;
- se o `recv` devolver `E_TOOBIG` ou `E_NOMEM`, a mensagem fica na fila. Põe em prática a tabela "Isolamento entre janelas" do `docs/SECURITY.md`.

**Quem fala com quem:**
- O `init` tem `DISPLAY` e `INPUT` e cria o compositor com `process_spawn`, dando-lhe esses handles e uma ponta de um **canal de controlo**. O `init` fica com a outra ponta.
- Uma aplicação **não se liga sozinha**: não há nomes globais. Para cada aplicação, o `init`:
  1. faz `channel_create`;
  2. envia **primeiro** uma ponta ao compositor num `NEW_CLIENT`, com o **nome confiável** da aplicação, com direitos `READ|WRITE`. Trata `E_AGAIN` com um número limitado de tentativas;
  3. **só depois** cria a aplicação, dando-lhe a outra ponta como **handle 1**, só com `READ|WRITE`. Sem `TRANSFER` nem `DUP`, a aplicação não pode passar a ligação, e o nome confiável, a outro processo.
  4. Em **qualquer** falha (tentativas esgotadas, `process_spawn` recusado), fecha as pontas que ainda tem, para não deixar um lugar ocupado.
- O compositor confirma com `handle_info` que o handle do `NEW_CLIENT` é um CHANNEL (tipo 8), e que `label_len` está entre 1 e 32 e o nome passa nas regras do texto.
  - Se recusar o `NEW_CLIENT` (limite de clientes, nome inválido, handle errado), fecha o canal recebido e regista o motivo. A aplicação vê `E_CLOSED` no seu handle 1.
- **Canal de controlo:** é lido como os outros, sem bloquear e com 16 mensagens por volta. Um `E_CLOSED` (o `init` morreu) mantém os clientes que já existem, mas não entram mais.

**Cada canal tem o seu conjunto de operações:**
- no canal de controlo só vale `0x40`;
- num canal de cliente só valem `0x01`–`0x06`.
- Qualquer outra é uma violação: no de controlo é ignorada e registada; num de cliente desliga o cliente. Um `NEW_CLIENT` vindo de uma aplicação nunca cria nada.

**Formato de cada mensagem** (uma mensagem do canal, little-endian, sem padding implícito):

| Campo | Tipo | Regra |
|---|---|---|
| `op` | u16 | operação (tabelas abaixo) |
| `len` | u16 | bytes da mensagem inteira, cabeçalho incluído. Tem de ser **exatamente** igual ao que o `channel_recv` devolveu **e** a `8 + campos fixos + partes variáveis` (`title_len`, `label_len`, `16 * count`). Não pode haver bytes a mais no fim. |
| `serial` | u32 | escolhido pelo cliente nos pedidos; as respostas repetem-no; os eventos espontâneos levam 0 |
| corpo | — | campos da operação, pela ordem indicada |

- **Violação do protocolo** (desliga o cliente: o compositor fecha os handles recebidos e o canal, e destrói as janelas):
  - `op` desconhecido ou de outro canal;
  - `len` errado;
  - número de handles diferente do da operação (0, salvo indicação);
  - campo reservado diferente de 0;
  - `slot` ≥ 2 ou `count` > 16;
  - texto inválido;
  - qualquer pedido antes do `HELLO`, ou um segundo `HELLO`.
- **Handles recebidos:** um handle que não fica guardado num slot é **fechado em qualquer caminho**: erro, violação ou substituição.
- **Texto:** UTF-8 válido, com tamanho explícito (`u16`). Títulos até 64 bytes; nomes do `init` de 1 a 32. A regra é uma **lista de permissão**: só passam os caracteres que a fonte do compositor sabe desenhar. Por omissão são o ASCII imprimível e as letras acentuadas do português; tudo o resto é recusado. Assim ficam de fora os controlos, os caracteres de formatação (como o RLO), os invisíveis e as marcas combinatórias. O desenho do título é sempre recortado ao retângulo da decoração.
- **Píxeis:** BGRA8888 com alfa direto (D-126), `stride = largura * 4`, sem padding entre linhas, com a largura **real** da janela (a do `WINDOW`).
- **Contas:** em u64 ou com `checked_*`. Primeiro verificam-se os lados, só depois o produto. Um retângulo com `x ≥ largura` ou `y ≥ altura` é vazio; os outros são recortados com contas sem overflow.

**Controlo (`init` → compositor):**

| op | Nome | Corpo | Handles |
|---|---|---|---|
| 0x40 | `NEW_CLIENT` | `u16 label_len`, `label` (≤ 32 B) | 1: CHANNEL do cliente (`READ\|WRITE`) |

**Pedidos (aplicação → compositor):**

| op | Nome | Corpo | Handles | Resposta |
|---|---|---|---|---|
| 0x01 | `HELLO` | `u32 version` (= 1) | 0 | `WELCOME` (versão diferente: desliga) |
| 0x02 | `CREATE_WINDOW` | `u32 width`, `u32 height`, `u16 title_len`, `title` | 0 | `WINDOW` ou `ERROR` |
| 0x03 | `ATTACH_BUFFER` | `u32 window`, `u32 slot` (0 ou 1) | 1: MEMORY | `ERROR` só se falhar |
| 0x04 | `COMMIT` | `u32 window`, `u32 slot`, `u16 count`, `u16 0`, `count` × {`u32 x, y, w, h`} (≤ 16; 0 = janela inteira) | 0 | `FRAME_DONE`; mais tarde `RELEASE` do outro slot |
| 0x05 | `SET_TITLE` | `u32 window`, `u16 title_len`, `title` | 0 | `ERROR` só se falhar |
| 0x06 | `DESTROY_WINDOW` | `u32 window` | 0 | — (desmapeia e fecha os buffers da janela) |

**Eventos (compositor → aplicação):**

| op | Nome | Corpo |
|---|---|---|
| 0x81 | `WELCOME` | `u32 version`, `u32 max_windows`, `u32 max_buffers` |
| 0x82 | `WINDOW` | `u32 window`, `u32 width`, `u32 height` (o tamanho **real**) |
| 0x84 | `RELEASE` | `u32 window`, `u32 slot` (o compositor deixou de ler esse buffer: pode ser reescrito) |
| 0x85 | `FRAME_DONE` | `u32 window`, `u32 0`, `u64 time_ns` (o último `COMMIT` apareceu no ecrã; `serial` 0) |
| 0x86 | `FOCUS` | `u32 window`, `u32 focused` (1 ganhou, 0 perdeu: tratar **todas** as teclas como largadas) |
| 0x87 | `KEY` | `u32 window`, `u16 code`, `u16 state` (0 largada, 1 premida, 2 repetição), `u32 modifiers`, `u32 char` (escalar Unicode do layout ativo, 0 se nenhum), `u64 time_ns` |
| 0x88 | `POINTER` | `u32 window`, `i32 x`, `i32 y` (coordenadas **locais**), `u32 buttons`, `u64 time_ns` |
| 0x89 | `POINTER_LEAVE` | `u32 window` |
| 0x8A | `CLOSE_REQUEST` | `u32 window` (o utilizador pediu para fechar; a aplicação decide) |
| 0xFF | `ERROR` | `u32 code`: 1 argumento inválido, 2 janela inexistente, 3 limite atingido, 4 buffer recusado |

**Janelas:**
- `window` é um identificador **do próprio cliente**: 16 bits de índice na tabela do cliente mais 16 bits de geração, que muda quando o índice é reutilizado.
  - O identificador de uma janela de outro cliente, ou de uma janela já destruída, é tratado como inexistente (`ERROR 2`).
  - Os eventos atrasados de uma janela destruída nunca se confundem com os de uma nova.
- **Tamanho real:** o compositor ajusta sempre a janela:
  - **reduz** até ela **e** a sua decoração caberem inteiras na área visível abaixo da barra de topo (a decoração fica sempre visível), e até `largura * altura * 4` ≤ 16 MiB, o máximo de um MEMORY;
  - **alarga**, se for preciso, até a decoração ter espaço para o nome confiável completo.
  - O tamanho real vem no `WINDOW`, e é ele que conta para os buffers.

`kitty_gfx::window_session::geometry::Workspace` reserva espaço para a
barra de topo e as decorações. O compositor fornece a posição preferida
e mede o nome confiável com o padding da decoração. `place_window`
recusa lados iguais a zero e nomes cuja largura não cabe. A geometria
ajustada separa decoração e conteúdo. `ClientSession::create_window`
usa esse mesmo conteúdo para criar os slots e responder com `WINDOW`.

**Buffers:**
- A aplicação cria o MEMORY (`mem_create`) com `largura * altura * 4` bytes, usando o tamanho **real**; o kernel arredonda a 4 KiB, mapeia-o com escrita, faz `handle_dup(h, READ|MAP|TRANSFER)` e envia essa cópia no `ATTACH_BUFFER` pedindo os direitos `READ|MAP`. A transferência tira a cópia à aplicação, que fica com o seu handle original.
- O compositor **recusa** (`ERROR 4`, fechando o handle) se:
  - o objeto não for um MEMORY (`handle_info` tipo 7);
  - os direitos não forem **exatamente** `READ|MAP`;
  - o `mem_size` não for exatamente `round_up(largura * altura * 4, 4096)`, com o tamanho **real**. O tamanho vem do kernel, nunca da mensagem, e um buffer maior do que a janela seria memória presa à custa do compositor.
- O compositor mapeia sempre só para leitura (`mem_map(h, 0)`).
- **Slots:** há dois por janela, e cada um está num de quatro estados: **livre** (sem buffer), **pronto** (com buffer, sem `COMMIT`, ou já largado), **pendente** (com `COMMIT` ainda não mostrado) e **no ecrã**.
  - **`ATTACH_BUFFER`:** só é aceite num slot livre ou pronto; nos outros dá `ERROR 1`. Substitui o buffer: o anterior é desmapeado e fechado **antes** de mapear o novo. O limite de 4 buffers por cliente é contado **depois** de largar o anterior.
  - **`COMMIT`:**
    - de um slot sem buffer dá `ERROR 4`;
    - de um slot pronto passa-o a pendente. Quando aparece no ecrã, o slot que lá estava passa a pronto e recebe `RELEASE`;
    - voltar a fazer `COMMIT` do slot que está no ecrã (só zonas novas) é permitido e não gera `RELEASE`;
    - voltar a fazer `COMMIT` de um slot pendente junta as zonas.
  - Até ao primeiro `COMMIT`, a janela mostra só a decoração.
- Depois de um `COMMIT`, a aplicação só reescreve o slot que estava no ecrã quando receber o `RELEASE` dele. Se não esperar, só a sua própria janela rasga: os píxeis nunca são interpretados.

**Limites:**
- 24 clientes, 4 janelas por cliente e **4 buffers por cliente** no total. Os mapeamentos do compositor ficam limitados a 24 × 4 = 96, mais o DISPLAY; o kernel tem de permitir pelo menos 128 (pré-requisito abaixo).
- Lado de pelo menos 1. O máximo real é o ecrã e os 16 MiB por buffer, porque o compositor reduz a janela.
- Com um ecrã de 1080p, cada buffer de janela inteira tem ~8 MiB: um só cliente com 4 buffers gasta metade dos 64 MiB de MEMORY do sistema, e dois esgotam-nos. Hoje isto já é um DoS possível entre aplicações confiáveis. As quotas da Fase 15 (por processo) e a escolha de tamanhos modestos pelas aplicações são a mitigação.
- 16 retângulos por `COMMIT`.
- Acima de um limite: `ERROR 3`, e o handle recebido é fechado.
- Até haver quotas de MEMORY e de canais por processo (Fase 15), uma aplicação pode gastar os 64 MiB de MEMORY e os 256 canais do sistema. As quotas são **pré-requisito para correr aplicações não confiáveis** (instaladas, Fase 18).

**Foco, input e confiança** (regras obrigatórias do compositor):
- **Posição e ordem:** só o compositor posiciona, empilha e dimensiona janelas. Não há pedidos de posição, "sempre por cima" nem ecrã inteiro para aplicações.
- **Foco:** nunca passa para outro cliente sem uma ação do utilizador (um clique ou o atalho de trocar de janela do compositor). Não há pedido de foco.
  - **Janela nova:** só recebe o foco se o seu cliente já o tiver, ou se for a primeira janela da sessão (antes de **alguma** janela ter existido). Caso contrário, vai para o **fundo** da pilha, com um indicador de atenção na decoração.
  - **Janela com foco destruída:** o foco passa para outra janela do **mesmo** cliente, se houver, e essa janela **sobe**. Se não houver, fica sem foco até ao próximo clique ou atalho.
  - A janela que recebe o foco sobe sempre para o topo.
- **Proteção contra cliques à traição:**
  - **Janelas recentes:** uma janela que apareceu, se mexeu, ficou descoberta ou subiu **sem** ser por um clique do utilizador nela (por exemplo, por passagem de foco) há menos de 500 ms não aceita cliques. O clique é deitado fora: não passa à janela de baixo e não dá o foco.
  - **Primeiro clique:** o primeiro clique numa janela sem foco **só** lhe dá o foco e a sobe. Esta subida, feita pelo próprio utilizador, não reinicia os 500 ms.
  - Nos dois casos, o clique abre uma **captura muda**: nenhuma janela recebe `POINTER` até todos os botões serem largados. Assim, nem um arrasto deixa passar o clique engolido.
- **Teclado:** cada `KEY` vai só para a janela com foco.
  - Ao mudar o foco, a janela que o perde recebe `FOCUS 0`.
  - As teclas premidas antes da troca não chegam à nova janela: nem o largar nem as repetições. O campo `modifiers` só conta modificadores premidos **depois** de a janela ganhar o foco.
  - O atalho de trocar de janela (Alt+Tab) é do compositor, como a SAK: o Tab com o Alt premido nunca é entregue, nem premido nem largado.
- **Rato:**
  - cada `POINTER` vai para a janela por baixo do cursor, pelo **retângulo** dela, incluindo os píxeis transparentes;
  - enquanto um botão estiver premido, os eventos vão para a janela onde o clique começou ("captura");
  - a captura acaba quando o botão é largado, quando essa janela é destruída, numa mudança de foco e com a SAK;
  - ao sair de uma janela, esta recebe `POINTER_LEAVE`.
- **Secure attention key:** Ctrl+Alt+Del, com o Ctrl e o Alt da esquerda ou da direita, por código físico. É **sempre** tratado pelo compositor: o Del premido com o Ctrl e o Alt em baixo nunca é entregue, nem premido nem largado. Sozinho, o Del é uma tecla normal.
  - Abre a UI confiável (trocar de janela, fechar, mais tarde o login e o bloqueio) e manda `FOCUS 0` à janela que tinha o foco, para ela largar o Ctrl e o Alt.
  - Enquanto a UI confiável estiver aberta, nenhuma aplicação recebe input.
  - Ao fechá-la, o foco volta à janela que o tinha (ou à escolhida na UI), com `FOCUS 1`.
- **Zona confiável:**
  - a barra de topo é só do compositor e nenhuma janela a pode cobrir;
  - a barra mostra o **nome confiável** da aplicação com foco (dado pelo `init`), sempre completo e com um estilo próprio;
  - as decorações também são do compositor: o nome confiável vem sempre completo, e só o título da aplicação é cortado quando falta espaço.
  - Uma aplicação pode **desenhar** uma imitação da barra ou de um ecrã confiável **dentro da sua janela**, por isso a única garantia real para o utilizador é a SAK: depois de Ctrl+Alt+Del, o que aparece é sempre o compositor.
- **Sem leitura do ecrã:** não há operação para ler o ecrã nem buffers de outros clientes. As capturas e a área de transferência (Fase 14) são do compositor e só por ação explícita do utilizador.

**O compositor nunca bloqueia num cliente:**
- Lê cada canal sem bloquear (`flags = 1`), **sempre** com um buffer de 512 B e 8 lugares para handles (assim o `E_TOOBIG` é impossível), e no máximo 16 mensagens por cliente em cada volta.
  - `E_AGAIN`: o cliente não tem mais nada.
  - `E_CLOSED`: destrói as janelas do cliente, desmapeia os buffers e fecha os handles.
  - **Qualquer outro erro** (`E_NOMEM`, `E_FAULT`, `E_TOOBIG`): desliga o cliente. Uma mensagem que fica na fila não pode prender o ciclo.
- **Eventos para um cliente:** passam por uma **fila ordenada de 32** por cliente. Um evento novo vai sempre para o fim, mesmo que a fila do kernel tenha espaço, e é enviado por ordem com `channel_send`. As exceções:
  - os `POINTER` de **movimento**, para a mesma janela e sem mudança de botões, juntam-se num só (o mais recente). As mudanças de botões nunca se juntam;
  - os `RELEASE` ficam pendentes num bit **por slot** e os `FRAME_DONE` num bit **por janela** (com o `time_ns` mais recente). Estes bits só são enviados quando a fila ordenada estiver vazia, depois de tudo o que lá está.
- **Contrapressão:** enquanto um cliente tiver respostas por entregar (`WELCOME`, `WINDOW`, `ERROR`), o compositor não lê mais pedidos dele.
- Se a fila de 32 encher, o cliente é desligado. É uma consequência aceite: uma aplicação que não lê eventos durante mais de ~1 s, com o utilizador a escrever, perde a ligação. Mais vale isso do que um compositor preso.

`ClientSession::enqueue` guarda respostas e transições de botões.
`enqueue_pointer_motion` junta apenas movimentos consecutivos para a
mesma janela e com a mesma máscara de botões. O transporte consulta
`can_read_requests` depois de enfileirar uma resposta e passa o
envio não bloqueante a `send_next`. Uma falha de envio mantém a mensagem
pendente. Uma fila cheia fecha a sessão para o transporte a recolher.

**Pré-requisitos do kernel** (CLAUDE, antes do compositor final):
- **esperar em vários objetos:** o compositor dorme até haver input **ou** uma mensagem de qualquer cliente;
- **`clock_now`** para o ritmo das frames e para os 500 ms da proteção de cliques;
- subir o limite de mapeamentos de MEMORY por processo para **128**;
- quotas de MEMORY e de canais por processo (Fase 15), antes de correr aplicações não confiáveis.

Até lá, um protótipo pode ler em ciclo, sem bloquear, e ceder o CPU com `yield`.

## Planeadas (assinaturas propostas, podem mudar)

| Interface | Fornece | Usa | Fase |
|---|---|---|---|
| ABI das syscalls (números, registos, códigos de erro) | CLAUDE | CODEX (userland) | 6 |
| Escrita e gestão de múltiplos mounts de disco | CODEX | CLAUDE (syscalls) | 9 |
| Handles e direitos: `Handle`, `Rights` (bits 0–15 genéricos `READ, WRITE, MAP, TRANSFER, DUP, EXEC`; 16–31 por tipo), `handle_close`, `handle_dup(h, rights_menores)`, `handle_info(h)` (D-058) | CLAUDE | CODEX (userland) | 6 |
| `process_spawn(imagem: Handle, handles: UserSlice<(Handle, Rights)>) -> Handle` — a única forma de dar autoridade a um processo novo (D-058) | CLAUDE | CODEX (init, shell) | 6 |
| `open_at(dir: Handle, caminho, rights) -> Handle`, sem caminhos globais; o VFS recusa sair do diretório do handle (D-058) | CLAUDE (syscall) + CODEX (VFS) | ambos | 7 |
| `struct InputEvent` unificado (teclado + rato: tipo, código, valor, timestamp) e `input::push(InputEvent)` chamada pelos drivers | CODEX (formato) + CLAUDE (entrega) | ambos | 11 |
| Objetos `DISPLAY` (`display_map(h, out) -> framebuffer WC + geometria`, exige `MAP`) e `INPUT` (`input_read(h, …)`); os handles são dados pelo kernel ao `init`, sem syscall de "abrir" (D-058) | CLAUDE | CODEX (compositor) | 10–11 |

## Esboços das Fases 15–17 (só desenho, vão mudar)

Assinaturas para o Codex poder planear. Nenhuma está implementada; cada
uma passa a INSTÁVEL na secção "Disponíveis hoje" quando entrar.

### Capacidades (Fase 6 → 15) — CLAUDE
```rust
// syscalls (rax = número; erros < 0 como na D-049, + E_BADSIG = -11)
handle_close(h) -> 0
handle_dup(h, rights) -> h2          // rights ⊆ rights(h), exige DUP
handle_info(h) -> (kind: u16, rights: u32)
process_spawn(image: Handle /*EXEC*/, handles: *const (u32, u32), n) -> Handle
// Fase 15: identidade e sessões
process_identity(h_proc) -> (uid, gid)         // exige READ no processo
session_create(h_accounts, uid, auth_token) -> h_session   // só o login
```
Tipos de objetos reservados: `CONSOLE`, `FILE`, `DIR`, `PROCESS`,
`CHANNEL`, `SHM`, `INPUT`, `DISPLAY`, `AUDIO`, `NET`, `SOCKET`,
`FIREWALL`, `AUDIT`, `ACCOUNTS`.

### Auditoria (Fase 15) — CLAUDE
```rust
// dentro do kernel (núcleo, drivers, VFS e stack de rede podem chamar)
pub fn audit::record(event: AuditEvent);   // nunca bloqueia, nunca aloca no caminho de IRQ
pub struct AuditEvent {
    pub time_ns: u64, pub uid: u32, pub pid: u32,
    pub kind: AuditKind,       // OpenProtected, NetRequest, PermChange, AuthFail, CapDenied, …
    pub object: u32,           // id estável do objeto, nunca um endereço do kernel
    pub result: i32,           // 0 ou código de erro
}
// user space: só quem tem um handle AUDIT com AUDIT_READ (a sessão de admin)
audit_read(h_audit, buf, max) -> n        // devolve eventos inteiros; o primeiro pode ser "perdidos: N"
```

### Criptografia (Fase 16) — CLAUDE, crate `kitty-crypto` (educativa, não auditada)
**Disponível hoje** (D-066, D-081), no `kitty-crypto`, usado pelo kernel e testável no host:
```rust
kitty_crypto::sha256::sha256(data) -> [u8; 32]   // ou Sha256::new / update / finish
kitty_crypto::sha512::sha512(data) -> [u8; 64]   // ou Sha512::new / update / finish (para o Ed25519)
kitty_crypto::ed25519::verify(public: &[u8; 32], msg, sig: &[u8; 64]) -> Result<(), VerifyError> // estrita: S < L, A e R canónicos e sem ordem pequena; a chave pública tem de vir de fonte confiável
kitty_crypto::chacha20::xor_stream(key, counter, nonce, data) -> Result<(), CounterOverflow>
kitty_crypto::poly1305::mac(key: &[u8; 32], msg) -> [u8; 16]        // chave de uso único
kitty_crypto::aead::seal(key: &[u8; 32], nonce: &[u8; 12], aad, data: &mut [u8]) -> Result<[u8; 16], CounterOverflow>
kitty_crypto::aead::open(key, nonce, aad, data: &mut [u8], tag: &[u8; 16]) -> Result<(), OpenError> // BadTag | TooLong
```
O `open` verifica a tag em tempo constante **antes** de decifrar. Com qualquer erro, `data` fica como estava, por isso nunca sai texto não autenticado. Nunca repetir um nonce com a mesma chave.

Planeado (o resto desta secção):
```rust
pub fn sha256(data: &[u8]) -> [u8; 32];
pub fn chacha20poly1305_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], buf: &mut [u8]) -> [u8; 16];
pub fn chacha20poly1305_open(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], buf: &mut [u8], tag: &[u8; 16]) -> Result<(), CryptoError>; // tag comparada em tempo constante
pub fn ed25519_verify(public: &[u8; 32], msg: &[u8], sig: &[u8; 64]) -> Result<(), CryptoError>;
pub fn argon2id(password: &[u8], salt: &[u8], params: Argon2Params, out: &mut [u8]) -> Result<(), CryptoError>;
pub fn rng::fill(out: &mut [u8]);           // CSPRNG do kernel
// user space
random_fill(buf, len) -> n                  // sem handle (D-058)
```
A assinatura (`ed25519_sign`) vive só na ferramenta do xtask, no host: a
chave privada nunca entra no kernel nem no repositório.

### Hooks do firewall (Fase 17) — CLAUDE fornece, CODEX (stack de rede) chama
```rust
pub enum Verdict { Accept, Drop, Reject }
pub struct PacketMeta { pub dir: Direction, pub proto: Proto, pub src: IpPort, pub dst: IpPort,
                        pub socket: Option<SocketId>, pub len: u16 }
pub fn firewall::check_inbound(meta: &PacketMeta) -> Verdict;   // antes de entregar a um socket
pub fn firewall::check_outbound(meta: &PacketMeta) -> Verdict;  // antes de enviar
pub fn firewall::check_bind(owner: Pid, proto: Proto, port: u16) -> Verdict;
pub fn firewall::check_connect(owner: Pid, dst: IpPort) -> Verdict;
// user space
fw_add_rule(h_fw, rule) -> id          // admin: exige FW_ADMIN
fw_add_block(h_fw, match, ttl_s) -> id // IDS: exige só FW_ADD_BLOCK (nunca abre)
fw_events(h_fw, buf, max) -> n         // metadados para o IDS, fila limitada
```
Regras: os hooks são chamados em contexto de IRQ ou de thread, nunca
alocam e nunca bloqueiam. Sem regra que aceite, a entrada é `Drop`.


### Verificação da entrega do Pantufa à shell

`cargo xtask test-shell --release --pantufa --cpus 4` testa a animação
e a shell no mesmo arranque. O runner espera o fim do arranque, o
marcador `[pantufa] animation complete` e o prompt antes de enviar
teclas. Depois verifica ajuda, edição, cancelamento e leitura do initrd.
A matriz release repete esta combinação em BIOS e UEFI.
