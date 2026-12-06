# Decisões técnicas

Formato: cada decisão tem um número fixo (`D-NNN`), data, autor, a decisão e
o porquê. Decisões não se apagam: se mudarem, acrescenta-se uma nova que
substitui a antiga ("Substitui D-xxx").

---

### D-001 — Stack base (2026-11-25, CLAUDE)
x86_64; Rust nightly + o mínimo de assembly (`asm!`/`global_asm!`); target
`x86_64-unknown-none`, `#![no_std]`, `#![no_main]`, `panic = "abort"`;
bootloader Limine; build com workspace Cargo + `cargo xtask`; QEMU para
testes; kernel monolítico modular com fronteiras claras (direção
microkernel). Definido pelos humanos no arranque do projeto.

### D-002 — Nightly fixado: `nightly-2026-11-20` (2026-11-25, CLAUDE)
**Porquê:** precisamos de funcionalidades instáveis — `per-package-target`
(D-003) no Cargo e `ptr_metadata`, que o crate `limine` usa. Fixar a data
garante builds reprodutíveis e que a CI usa exatamente o mesmo compilador.
Atualizar o nightly é um PR próprio.

### D-003 — `per-package-target` + `forced-target` no kernel (2026-11-25, CLAUDE)
`kernel/Cargo.toml` tem `forced-target = "x86_64-unknown-none"`; o `xtask`
compila para o host. **Porquê:** assim `cargo build`, `cargo clippy` e
`cargo fmt` na raiz do workspace fazem a coisa certa sem flags extra, e a CI
corre exatamente o comando pedido nas regras (`cargo clippy -- -D warnings`).
Alternativa rejeitada: `--target` em todos os comandos (fácil de esquecer e
clippy passaria a verificar o kernel para o host).

### D-004 — Limine v11, binários fixados por commit (2026-11-25, CLAUDE)
O `xtask` descarrega o branch oficial `v11.x-binary` **no commit
`5be26a73d7b7b4d4477d18be94e1d16e615adf56`** (Limine 11.4.1) para
`build/limine` (não é commitado). **Porquê:** fixar o commit impede que uma
alteração (ou comprometimento) do branch mude o bootloader sem revisão
(segurança da cadeia de fornecimento). Atualizar = PR que muda a constante
`LIMINE_COMMIT` em `xtask/src/main.rs`.

### D-005 — Crate `limine` 0.6.5; `bitflags` ainda não usado (2026-11-25, CLAUDE)
A série 0.6 tem a API nova (mantida por Julian Scheffers) com suporte até à
base revision 6. Só o módulo `arch/x86_64/boot.rs` usa o crate. `bitflags`
continua permitido mas só entra quando houver flags (Fase 2/3).

### D-006 — Base revision do protocolo Limine fixada em 3 (2026-11-25, CLAUDE)
Pedimos explicitamente a revisão 3 em vez de "a mais alta que o crate
conhece". **Porquê:** a revisão define a semântica do arranque (o que está
mapeado, em que estado fica a máquina). Fixá-la evita que um update do
crate mude isso em silêncio. Se o Limine não suportar a revisão, o kernel
escreve um aviso na série e pára.

### D-007 — Imagem do kernel estática no topo de 2 GiB, W^X por segmento (2026-11-25, CLAUDE)
`-C relocation-model=static -C code-model=kernel`, kernel ligado em
`0xFFFFFFFF80000000`, um `PT_LOAD` por tipo de permissão (R / RX / R / RW),
alinhados a 4 KiB, e `.requests` em segmento só de leitura.
**Porquê:** W^X logo desde o arranque, sem esperar pela nossa paginação
(Fase 3). **Consequência:** sem KASLR por agora; na Fase 8 o kernel passa a
PIE (relocatable) e o Limine aplica o deslocamento aleatório.

### D-008 — Confinamento do `unsafe` imposto pelo compilador (2026-11-25, CLAUDE)
`#![deny(unsafe_code)]` no crate e `#[allow(unsafe_code)]` apenas em
`mod arch`, `mod mm` e `mod sync`. **Porquê:** a regra "unsafe só em
arch/mm/hw" deixa de depender de revisão humana — o compilador recusa
`unsafe` noutro sítio. **Ambiguidade resolvida:** `sync/` entra na lista
porque um lock é, por definição, o código que transforma acesso partilhado a
`UnsafeCell` num `&mut T` seguro; não é possível escrevê-lo sem `unsafe`.
Também adicionámos `deny(clippy::multiple_unsafe_ops_per_block)`: cada
operação unsafe tem o seu bloco e a sua justificação.

### D-009 — Consola inicial dentro do kernel (2026-11-25, CLAUDE)
Uma UART 16550 mínima em modo polling (`arch/x86_64/serial.rs`) e uma
consola de texto no framebuffer (`console/`) fazem parte do núcleo, não de
`drivers/`. **Porquê:** são precisas antes de existir qualquer
infraestrutura de drivers (e para o panic handler). O driver de UART
completo (interrupções, input) continua a ser do Codex em `drivers/`.

### D-010 — `Port::new` é unsafe, `read`/`write` são seguros; sem `nomem` (2026-11-25, CLAUDE)
**Porquê:** o perigo de uma porta I/O não está em cada acesso, mas em *qual*
porta é (algumas programam DMA para memória arbitrária). Quem cria o `Port`
garante que é inofensivo; o resto do código usa-o sem `unsafe`. Os blocos
`asm!` não usam `options(nomem)` para servirem de barreira de memória do
compilador (uma escrita numa porta pode iniciar DMA que lê memória escrita
antes).

### D-011 — Arranque local por UEFI a partir de uma pasta; ISO para BIOS (2026-11-25, CLAUDE)
`cargo xtask run`/`test` usam UEFI (OVMF) com uma pasta `build/esp` exposta
pelo QEMU como disco FAT (vvfat). `--bios` gera uma ISO híbrida
BIOS+UEFI com `xorriso`. **Porquê:** no Windows não há `xorriso`; o caminho
UEFI não precisa de nenhuma ferramenta de imagens. A CI testa os dois.

### D-012 — Fonte 8x8 de domínio público (2026-11-25, CLAUDE)
Os glifos seguem a tabela `font8x8_basic` (domínio público), desenhados a
2x (células 16x16). Sem licenças a gerir.

### D-013 — QEMU com `-machine q35 -cpu max` (2026-11-25, CLAUDE)
`q35` é um chipset moderno (PCIe, AHCI). `-cpu max` expõe todas as
funcionalidades que o QEMU consegue emular, incluindo NX, SMEP, SMAP e UMIP,
que vamos ativar nas Fases 3 e 6.

### D-014 — Saída do QEMU nos testes só com a feature `qemu-exit` (2026-11-25, CLAUDE)
O kernel só escreve na porta `0xF4` (isa-debug-exit) se for compilado com
`--features qemu-exit` (o `cargo xtask test` faz isso). Códigos: `0x10`
sucesso → QEMU sai com 33; `0x11` falha → 35. **Porquê:** kernels normais
nunca tocam numa porta de teste em hardware real; e evitamos o código 1, que
o QEMU também usa para os seus próprios erros.

### D-015 — CI inicial criada pelo Claude, passa para o Codex (2026-11-25, CLAUDE)
A CI é área do Codex, mas o PR de arranque precisa dela para provar que o
kernel arranca. Criei a versão inicial (`.github/workflows/ci.yml`:
fmt, clippy, teste de arranque UEFI/BIOS/release). A partir daqui é do
Codex. As actions estão fixadas por SHA de commit.

### D-100 — Validar os relatórios de exceção na CI (2026-11-25, CODEX)
A CI corre o arranque normal e os autotestes de #PF e #DF em QEMU com BIOS
e UEFI, em debug e release. Confirma na porta série a entrada no handler de
#BP e o regresso ao arranque. Para #PF e #DF, confirma o panic e os campos
esperados no relatório. Cada cenário tem um log próprio.

Um código de saída de panic também pode ser produzido por uma falha
diferente da esperada. Os marcadores do relatório distinguem os cenários.
A matriz cobre os dois firmwares e verifica o efeito das otimizações do
compilador nos autotestes.

### D-016 — `xtask` só com a biblioteca padrão (2026-11-25, CLAUDE)
A política de dependências aplica-se também ao `xtask`: sem `clap`,
`anyhow`, etc. O parsing de argumentos é manual e simples.

### D-017 — O compositor corre em user space (2026-11-25, CLAUDE)
O compositor / gestor de janelas (Fase 13) é um **processo normal em ring
3**, não código do kernel. **Porquê (segurança):**
- O compositor processa input complexo e não confiável: conteúdo de buffers
  de todas as aplicações, mensagens do protocolo de janelas, eventos de rato
  e teclado. Um bug aí, no kernel, daria controlo total da máquina; em user
  space, fica contido num processo com só as capacidades `DISPLAY` e
  `INPUT`.
- Mantém o kernel pequeno (menos código privilegiado = menos superfície de
  ataque) e segue a direção microkernel do projeto (D-001).
- Se o compositor falhar, o kernel continua de pé e pode reiniciá-lo.

**Custo:** cada frame implica IPC e trocas de contexto. Mitigação: zero
cópias de píxeis (memória partilhada, Fase 12), mensagens pequenas, só se
redesenham as zonas alteradas. Medimos antes de otimizar.

### D-018 — Objetos do kernel com handles e direitos, desde a Fase 6 (2026-11-25, CLAUDE)
Buffers partilhados, canais, o ecrã e o input são **objetos do kernel**. Um
processo só lhes chega através de um *handle* (índice na sua tabela de
handles) com **direitos** explícitos (ex.: `READ`, `WRITE`, `MAP`,
`TRANSFER`). Não há nomes globais nem IDs adivinháveis.
**Porquê:** é o modelo de capacidades da Fase 8 introduzido cedo. Partilhar
um buffer passa a ser "enviar um handle com menos direitos por um canal" —
o kernel verifica tudo e é impossível um processo aceder a um buffer que
ninguém lhe deu. A tabela de handles nasce com os processos (Fase 6) para
não ter de ser retrofitted mais tarde.

### D-019 — Input só é entregue ao processo com a capacidade `INPUT` (2026-11-25, CLAUDE)
Os drivers (Codex) produzem `InputEvent`s unificados; o kernel entrega-os
**só** ao processo que tem a capacidade `INPUT` (o compositor), que os
encaminha para a janela com foco. As aplicações nunca leem input global.
**Porquê:** impede keyloggers e que uma aplicação veja cliques/teclas
destinados a outra.

### D-102 — Descodificar o teclado PS/2 em Set 2 (2026-11-25, CODEX)
O crate interno `kitty-ps2` processa um byte de cada vez e produz eventos
de teclas físicas. Compila em `no_std`, sem alocação, `unsafe` ou crates
externos. O transporte do i8042 fornece o fluxo Set 2 sem tradução e o
layout e o timestamp são aplicados pela camada de input.

A separação permite exercitar todas as transições com bytes arbitrários
no host e em Miri. A tabela de teclas preserva posições que têm o mesmo
código base, como a seta para cima e o 8 do teclado numérico, bem como
a tecla adicional ISO. [Referência de códigos](https://github.com/qemu/keycodemapdb/blob/master/data/keymaps.csv)

### D-020 — Tipos de cache (PAT) geridos pelo VMM (2026-11-25, CLAUDE)
O roadmap pede o framebuffer com write-combining. Programar o MSR `IA32_PAT`
e escolher os bits PAT/PCD/PWT das entradas de página é paginação, logo
núcleo (Claude, Fase 3). O VMM expõe `CacheType { WriteBack,
WriteCombining, Uncached }` nas APIs de mapeamento; o Codex usa-o na Fase 10.
**Porquê WC:** escritas no framebuffer são agrupadas em rajadas em vez de
irem uma a uma para o barramento — tipicamente várias vezes mais rápido a
desenhar; ler do framebuffer continua lento, daí o double buffering em RAM.

### D-021 — IPC: canais com mensagens pequenas + dados grandes por memória partilhada (2026-11-25, CLAUDE)
Canais bidirecionais com fila limitada (sem alocação sem limite pedida pelo
user space → sem DoS de memória do kernel). Cada mensagem tem bytes
copiados (tamanho máximo fixo, pequeno) e pode transportar handles. Píxeis
e outros dados grandes vão sempre em buffers partilhados: zero cópias.
**Porquê:** copiar mensagens pequenas é mais rápido e mais seguro do que
partilhar memória para tudo (o recetor recebe uma cópia que o emissor já não
pode alterar — sem double fetch / TOCTOU).

### D-022 — Stubs de interrupção próprios em assembly, não `extern "x86-interrupt"` (2026-11-25, CLAUDE)
Cada vetor tem um stub de 3–4 instruções (`global_asm!` em `trap.rs`) que
põe a pilha sempre no mesmo formato e salta para uma rotina comum, que
guarda os 15 registos gerais e chama `trap_dispatch(&mut TrapFrame)`.
**Porquê:** temos todos os registos numa só struct (relatórios de crash
completos agora; na Fase 5 o scheduler troca de thread trocando o frame),
funciona sem features instáveis e são ~40 linhas de assembly auditáveis. O
ABI `x86-interrupt` é instável e só dá RIP/CS/RFLAGS/RSP/SS.

### D-023 — Relatórios com endereços só na porta série (2026-11-25, CLAUDE)
`console::debug_print` escreve **só** na série. O relatório completo de
uma exceção (registos, CR2, RIP) vai para lá; o ecrã mostra só o nome da
exceção. **Porquê:** o ecrã vai ser visível ao user space e os endereços
do kernel anulariam o KASLR (Fase 8). A série é o canal de debug do
programador e nunca será exposta a processos de user.

### D-024 — Layout da GDT preparado para `syscall`/`sysret` (2026-11-25, CLAUDE)
`null, kernel code (0x08), kernel data (0x10), user data (0x18), user code
(0x20), TSS (0x28)`. **Porquê:** o `sysret` calcula os seletores de user a
partir do MSR STAR (SS = base+8, CS = base+16), o que obriga "user data"
a vir imediatamente antes de "user code". Já fica certo para a Fase 6.

### D-025 — Pilhas IST estáticas de 16 KiB, sem página de guarda até à Fase 3 (2026-11-25, CLAUDE)
Três pilhas IST (double fault, NMI, machine check) em `.bss`. Ainda não há
página de guarda porque a paginação é do Limine; na Fase 3 passam a ter
uma página não mapeada por baixo. 16 KiB chegam com folga para o relatório
(que não aloca e usa pouca pilha).

### D-026 — IDT com DPL 0 em todos os vetores e só interrupt gates (2026-11-25, CLAUDE)
**Porquê:** com DPL 0, o user space (Fase 6) não consegue disparar nenhum
vetor com `int n` (dá #GP). Interrupt gates (e não trap gates) desligam
o IF na entrada, por isso um handler nunca é interrompido antes de guardar
o estado. Vetores sem handler ficam "não presentes" (#NP em vez de saltar
para lixo).

### D-027 — Autotestes de falhas como features do kernel (2026-11-25, CLAUDE)
`selftest-page-fault` e `selftest-double-fault` provocam a falha logo após
o arranque; `cargo xtask test --features <f> --expect-panic` verifica que
o QEMU sai com 35 e que a série tem `KERNEL PANIC`. As features nunca
estão ativas em builds normais. Integrá-los na CI e verificar o conteúdo
do relatório é do Codex.

### D-028 — PMM: base de dados de frames com lista livre fora de banda (2026-11-25, CLAUDE)
Cada frame físico de 4 KiB tem uma entrada `FrameInfo { refcount, next_free,
dirty }` (12 bytes, ~0,3 % da RAM) guardada num bloco de RAM reservado no
arranque. Alocar e libertar são O(1) (pilha de frames livres).
**Porquê fora de banda:** muitos kernels guardam o ponteiro "próximo livre"
*dentro* do frame livre. Um bug de use-after-free que escreva nesse frame
corrompe o alocador e pode fazê-lo devolver um endereço escolhido pelo
atacante. Aqui o link vive na base de dados, onde nenhum dono de frame chega.
**Contagem de referências** (GUI-PREP): o mesmo frame pode estar mapeado em
vários espaços de endereçamento; só volta à lista livre quando a última
referência desaparece. `PhysFrame` é um tipo com dono (não `Copy`): o
compilador impede libertar duas vezes a mesma referência, e o `Drop` liberta.
**Zeros:** um frame é limpo quando a última referência sai, e os frames que
vêm do bootloader são limpos na primeira alocação (arranque rápido). Todo o
frame entregue está a zeros. Double free e overflow da contagem são bugs
fatais (panic) em vez de corrupção silenciosa.
**Limitações:** a memória "bootloader reclaimable" ainda não é reutilizada
(tem a pilha de arranque e o memory map); índices de 32 bits limitam a 16 TiB.

### D-029 — Tabelas de páginas próprias, construídas a partir das do Limine (2026-11-25, CLAUDE)
O kernel cria o seu PML4 e muda o CR3 no arranque. Os endereços físicos de
cada página do kernel são lidos **das tabelas do Limine** (e não calculados
com uma fórmula), por isso não dependemos de como o Limine dispôs a imagem
na RAM. Antes de carregar o CR3 verificamos que o código e a pilha em uso
estão mapeados (senão seria um triple fault sem diagnóstico).
- As 256 entradas da metade do kernel no PML4 são **pré-alocadas** (1 MiB):
  na Fase 6 cada processo copia estas entradas e vê automaticamente tudo o
  que o kernel mapear depois.
- O HHDM usa **páginas de 2 MiB** sempre que possível (~512× menos entradas
  e menos falhas de TLB) e todas as entradas do kernel são **globais**
  (CR4.PGE): sobrevivem às trocas de CR3.
- Permissões do HHDM por tipo de região: RAM e ACPI RW+NX; a imagem do
  kernel **só de leitura** (senão o `.text` podia ser reescrito pelo alias
  do HHDM, contornando o W^X); o framebuffer em write-combining; regiões
  "reserved"/"bad" não são mapeadas.

### D-030 — Páginas de guarda: memória em `.bss` que fica por mapear (2026-11-25, CLAUDE)
A pilha principal (64 KiB) e as 3 pilhas IST (16 KiB) vivem em `.bss`,
cada uma com uma página de 4 KiB por baixo que **não** é mapeada nas nossas
tabelas. Um stack overflow bate na página de guarda → #PF → (a entrega do
#PF também falha) → double fault na pilha IST. Assim não é preciso reescrever
a TSS depois do arranque (evita escritas não atómicas a entradas IST que um
NMI podia ler a meio). Depois de mudar o CR3, o kernel salta para a pilha
principal com `run_on_main_stack` e abandona a pilha do Limine.

### D-031 — GDT e IDT em páginas próprias, só de leitura (2026-11-25, CLAUDE)
A GDT e a IDT ocupam cada uma uma página alinhada e são mapeadas só de
leitura. Um atacante com uma primitiva de escrita no kernel já não consegue
desviar exceções reescrevendo a IDT. **Detalhe:** o CPU escreve o bit
"accessed" de um descritor na primeira vez que o segmento é carregado; esse
bit é pré-ativado em todos os descritores para o CPU nunca precisar de
escrever na GDT. A TSS continua RW (o RSP0 muda a cada troca de thread na
Fase 6).

### D-032 — W^X garantido na construção e auditado no arranque (2026-11-25, CLAUDE)
`MapFlags` com `writable && executable` é recusado por `map_4k`/`map_2m`
(`MapError::WriteAndExecute`), mapear por cima de um mapeamento existente é
um erro, e o bit "user" é recusado na metade do kernel. Depois de construir
as tabelas, uma auditoria percorre toda a metade do kernel e **o arranque
pára** se encontrar alguma página W+X ou acessível ao user.

### D-033 — `map_mmio` é unsafe e recusa RAM (2026-11-25, CLAUDE)
Mesmo raciocínio do `Port::new` (D-010): o perigo está em *que* dispositivo
se mapeia (DMA). `map_mmio` mapeia numa janela própria (1 TiB a partir de
`0xFFFF_D000_0000_0000`), nunca executável, e **recusa intervalos que
coincidam com RAM ou firmware** do memory map (um alias MMIO de RAM
contornaria todas as outras proteções). O `MmioRegion` devolvido só faz
acessos voláteis, com limites e alinhamento verificados.

### D-034 — PAT programado no arranque (2026-11-25, CLAUDE)
`IA32_PAT = 0x0007_0106_0007_0106`: índice 0 = WB, 1 = WC, 2 = UC-, 3 = UC
(4–7 repetem). `CacheType` escolhe os bits PWT/PCD das entradas. É feito com
`wbinvd` antes, imediatamente antes de carregar as tabelas novas.

### D-035 — Heap do kernel: classes de tamanho + páginas com guarda (2026-11-25, CLAUDE)
**Pequenas** (≤ 2048 bytes): 8 listas livres (16…2048 bytes); quando uma
classe fica vazia recebe uma página nova cortada em pedaços iguais. O(1),
pedaços naturalmente alinhados ao tamanho. **Grandes**: páginas mapeadas a
pedido na região do heap (`0xFFFF_C000_0000_0000`, 1 TiB), seguidas de uma
**página de guarda por mapear**; ao libertar, as páginas são desmapeadas e
devolvidas ao PMM (que as limpa).
**Endurecimento:** pedaços pequenos são limpos a zero ao libertar (toda a
alocação já vem a zeros); o link da lista livre guardado no pedaço é
**codificado** (`next ^ (pedaço >> 12) ^ segredo`, "safe linking") e
validado ao tirar da lista — um use-after-free que o reescreva é detetado
em vez de devolver um endereço escolhido pelo atacante; libertar o pedaço
que já está à cabeça da lista (double free comum) é detetado.
**Limitações conhecidas:** o segredo vinha do TSC (fraco); desde a Fase 8
vem do RNG do kernel, semeado antes do heap (ver D-068); o espaço virtual das alocações grandes não é reutilizado (1 TiB
chega por agora); o heap usa `SpinLock` sem desligar interrupções, por isso
**não se pode alocar em handlers de interrupção** até à Fase 4.
Ordem de locks: heap → espaço de endereçamento do kernel → PMM.

### D-036 — `xtask test --expect <texto>` (2026-11-25, CLAUDE)
Em release, o LLVM pode eliminar pares alloc/dealloc e outros testes; um
autoteste de falha que entrasse em panic por outra razão passava por
engano. Com `--expect` o teste exige o texto do relatório (ex.:
`"protection violation on write"`). Os autotestes do núcleo devem ser
sempre corridos com `--expect`.

### D-101 — Testes QEMU das proteções de memória (2026-11-25, CODEX)
`cargo xtask test-memory` reutiliza o teste de arranque e as expectativas
da D-036. Ativa uma única feature de falha de cada vez e guarda a saída
série de cada execução. Os testes exigem que o PMM, a auditoria W^X, a
pilha guardada, o heap e o MMIO passem antes de confirmar o relatório de
falha. A CI corre os testes em BIOS e UEFI, em debug e release.

Isolar os autotestes e verificar a ordem dos relatórios distingue o panic
esperado de uma falha prematura. Os testes de validação dos logs correm
no host e em Miri.

### D-037 — `IrqSpinLock` em todos os locks globais; `cli`/`sti`/`hlt` sem `nomem` (2026-11-25, CLAUDE)
Um handler que tente apanhar um lock que o código interrompido já tem fica
a girar para sempre (no mesmo CPU o dono nunca volta a correr). O
`IrqSpinLock` desliga as interrupções **antes** de apanhar o lock e repõe o
estado anterior **depois** de o libertar (por esta ordem; ao contrário
haveria uma janela para o deadlock). Aninhar funciona: só o guard exterior
volta a ligar as interrupções. Consola, PMM, espaço do kernel, memory map,
heap e tabela de IRQs passaram todos a `IrqSpinLock`.
**Mesma lição da #7:** os `asm!` de `cli`, `sti` e `hlt` tinham `nomem`, o
que deixava o compilador mover acessos à memória para dentro ou para fora
da secção crítica. Agora são barreiras de memória do compilador. O idle usa
`sti; hlt` numa só instrução `asm!`: o `sti` só tem efeito depois da
instrução seguinte, por isso nenhuma interrupção se "perde" entre os dois.

### D-038 — Drivers sem `unsafe`: `kitty-hal` + portas reclamáveis (2026-11-25, CLAUDE)
Os crates de `drivers/` (Codex) são `#![forbid(unsafe_code)]` e não
dependem do kernel. Falam com o hardware só através dos traits do crate
`kitty-hal` (`PortBlock` para portas I/O, `RegisterBlock` para MMIO). O
kernel implementa-os sobre as suas camadas `unsafe` auditadas e entrega
**objetos-capacidade** só para os registos permitidos:
`arch::legacy::claim(LegacyDevice::I8042)` devolve um `LegacyPorts` que só
deixa tocar em 0x60 e 0x64 (a 0x61, controlo do altifalante/NMI, fica de
fora). Cada dispositivo só pode ser reclamado uma vez. A cola entre um driver
e o kernel vai em `kernel/src/devices/<dispositivo>.rs`, em Rust seguro (o
lint do crate proíbe `unsafe` aí). **Porquê:** todo o `unsafe` de hardware
fica num sítio pequeno e revisto, e um bug num driver não consegue tocar em
portas ou memória que não lhe foram dadas — o primeiro passo para mais tarde
mover drivers para user space (D-001).
**Valores também filtrados** (encontrado pelo `security-reviewer`): mesmo sem
DMA, alguns registos afetam a máquina inteira. Na porta de comando do i8042,
`0xFE` reinicia o CPU e `0xD1` escreve o output port (reset e **A20 gate**:
desligar o A20 sobrepõe endereços físicos, ou seja, corrupção de memória
provocada por código "seguro"). Por isso só passam os comandos de uma lista
(`I8042_ALLOWED_COMMANDS`), e no CMOS o bit "desligar NMIs" é sempre limpo.

### D-039 — PIC 8259 como controlador de arranque; EOI pelo núcleo (2026-11-25, CLAUDE)
O núcleo traz um driver mínimo do 8259 (só portas I/O): remapeia as linhas
para 0x20–0x2F (de origem iam para 0x08–0x0F, em cima das exceções — 0x08 é
o double fault!) e deixa-as todas mascaradas até alguém registar. Assim as
IRQs funcionam já, antes de existir driver de APIC. O driver de I/O APIC do
Codex implementa o trait `InterruptController` e toma o lugar do PIC com
`irq::set_controller`, que mascara o PIC por completo.
**EOI:** é o núcleo que o envia, depois de o handler voltar, para todos os
vetores 0x20–0xEF (exceto IRQs espúrios), **haja ou não handler**: decidir
por "está registado?" deixaria o bit "em serviço" preso se a linha fosse
desregistada com a interrupção a caminho (SMP), bloqueando essa linha e as de
menor prioridade. Um driver nunca envia EOI.
**Mapa de vetores:** 0x20–0x2F PIC, 0x30–0xEF dinâmicos (`register_isa`),
0xF0–0xFE internos do kernel, 0xFF espúrio do APIC.

### D-040 — `devices::init()`: o ponto de ligação dos drivers (2026-11-25, CLAUDE)
Corre uma vez no CPU de arranque, depois do heap e do núcleo de interrupções
e **antes** do `sti`. Um driver pode alocar, reclamar o hardware e registar
o seu IRQ sem correr o risco de receber a primeira interrupção a meio da
inicialização. O kernel passou a terminar o arranque em idle com as
interrupções ligadas (em vez de `cli; hlt`).

### D-041 — Descoberta ACPI no núcleo: validar e copiar a MADT (2026-11-26, CLAUDE)
O kernel segue RSDP → XSDT/RSDT → MADT (o RSDP do Limine rev. 3 é um
endereço **físico**) e valida cada passo: assinaturas, checksums (incluindo
o estendido do RSDP v2), comprimentos (cabeçalho ≥ 36, tabela ≤ 64 KiB).
A memória de firmware é lida com `vmm::copy_from_firmware`: cada tabela
é **copiada** (leitura volátil, byte a byte, por um mapeamento temporário
só de leitura e NX que é removido a seguir) e **validada sobre a cópia**.
Só aceita memória de firmware por *allow-list*: regiões ACPI/reservadas do
mapa de memória ou a área da BIOS (0x80000–0xFFFFF); recusa sempre RAM do
kernel (também dentro da área da BIOS, onde abaixo de 640 KiB costuma haver
RAM normal), a gama APIC/HPET 0xFEC00000–0xFEFFFFFF e a página do LAPIC (o
UEFI reporta MMIO como "reserved") e **buracos do mapa** (normalmente MMIO:
ler aí pode ter efeitos laterais, e um alias WB de uma página UC é
comportamento indefinido). Máximo 64 KiB por
tabela e 256 entradas da XSDT/RSDT. Não fica nenhuma referência longa a
memória de firmware (que tem alias RW no HHDM e pode ser alterada por
SMM/AML). Sem MADT válida, o kernel fica no PIC 8259.
*Revisto depois do `security-reviewer`:* a 1.ª versão devolvia
`&'static [u8]` sobre a memória de firmware (promessa de imutabilidade
falsa), usava uma deny-list (aceitava MMIO) e validava o checksum na
memória de firmware antes de copiar (dupla leitura).

### D-042 — Capacidades APIC com filtro de valores (2026-11-26, CLAUDE)
`arch::apic::local_apic()` e `arch::apic::io_apic(phys)` devolvem objetos
que implementam `kitty_hal::RegisterBlock`, mapeados UC e NX, com dono único.
- A base do local APIC vem **só** do MSR IA32_APIC_BASE (nunca do driver);
  em modo x2APIC (registos por MSR) devolve `X2Apic` e o kernel fica no PIC.
- Um I/O APIC só é concedido num endereço que a **cópia da MADT validada
  pelo kernel** declara.
- Acessos de 32 bits, alinhados, dentro da janela (LAPIC 0x400, I/O APIC
  0x20); 64 bits recusados.
- **Valores filtrados por allow-list** (mesma lição do A20, D-038): o
  **ICR** do local APIC não é escrevível (enviaria INIT/SIPI a outros CPUs,
  que passariam a executar código num endereço físico baixo: tomada total
  da máquina); modos de entrega permitidos: LVT timer/erro só Fixed,
  LINT0/1 Fixed/NMI/ExtINT, redireções Fixed/Lowest-priority/NMI/ExtINT
  (SMI, INIT e reservados recusados); entradas Fixed/Lowest-priority não
  mascaradas só com **vetores 0x20–0xEF** (0x10–0x1F cairiam em stubs de
  exceção que esperam um código de erro e desalinhariam a pilha); SVR só
  com o vetor espúrio 0xFF.
- **I/O APIC:** seletor e janela sob um `IrqSpinLock` interno da
  capacidade (sem TOCTOU entre verificar e escrever, nem de um handler nem
  de outro CPU) e o IOREGSEL é **reposto em hardware a cada novo dono**
  (antes, um seletor deixado por outro dono permitia contornar o filtro).
  Endereços de I/O APIC cuja janela toque na página do local APIC ou noutro
  I/O APIC são descartados (uma MADT hostil podia apontar um "I/O APIC" para
  o ICR); a versão lida tem de ser plausível.

### D-043 — Módulo initrd: validado pelo núcleo, entregue só de leitura (2026-11-26, CLAUDE)
O initrd é o módulo do Limine com a string `kitty-initrd`
(`module_string: kitty-initrd` no `limine.conf`). No arranque, o kernel lê
diretamente o endereço, o tamanho e a string de cada módulo (o
`File::cmdline()` do crate `limine` faz `unwrap()` a UTF-8 inválido e daria
panic; o `File::data()` cria um slice a partir de valores não verificados),
compara a string **exatamente** (no máximo 64 bytes lidos), e recusa se
houver mais do que um módulo marcado (ambíguo). Depois das nossas tabelas
de páginas estarem ativas, `vmm::initrd_slice` exige tamanho 1 B–128 MiB e
que **todo** o intervalo físico esteja numa única região "kernel and
modules" do mapa, que **não se sobreponha a nenhuma página física da imagem
do kernel** (verificado página a página nas nossas tabelas: a imagem tem o
mesmo tipo no mapa e páginas `.data`/`.bss` escrevíveis — um "módulo" por
cima dela seria um alias imutável de memória que o kernel escreve e uma
fuga de dados do kernel para o VFS), e que todas as suas páginas do HHDM
estejam mapeadas **só de leitura** (uma página partilhada com uma região
ACPI podia ter ficado RW). Mais de 64 módulos → recusado (não se sabe se
há outro `kitty-initrd` escondido). O PMM nunca entrega estas páginas, por
isso o `&'static [u8]` é sólido durante toda a vida do kernel.
*Revisto depois do `security-reviewer`*, que confirmou o caso da
sobreposição com a imagem do kernel. Sem módulo, ou módulo recusado: o arranque
continua sem initrd (diagnóstico), com a razão escrita no log.

### D-044 — `unsafe` permitido em `sched/` (2026-11-26, CLAUDE)
Trocar de pilha (chamar `arch::x86_64::context::switch`) e voltar a fazer
de um endereço um `fn()` não se consegue em Rust seguro, e o scheduler é o
único dono dessas operações. Tal como o `sync/` (D-008), o `sched/` entra na
lista de módulos com `#[allow(unsafe_code)]`. Cada bloco tem `// SAFETY:` e
está em `docs/UNSAFE.md`.

### D-045 — Threads do kernel e scheduler preemptivo round-robin (2026-11-26, CLAUDE)
- **Troca de contexto mínima** (`context.rs`): guarda os 6 registos
  callee-saved e o RSP, carrega o RSP da outra thread e faz `ret` para
  dentro dela (14 instruções). Os caller-saved já são guardados pelo
  compilador à volta da chamada; o kernel não usa SSE (sem estado de FPU);
  a troca é sempre feita com interrupções desligadas. Uma thread parada é
  só o seu RSP.
- **Pilhas** (`mm/stack.rs`): slots de 64 KiB na região
  `0xFFFF_E000_0000_0000`, com 32 KiB de pilha RW+NX, **página de guarda**
  por baixo e espaço por mapear por cima; slots reutilizados; frames limpos
  pelo PMM ao libertar.
- **Preempção:** o timer chama `sched::tick()`, que só marca um pedido
  (atómico, sem lock). A troca acontece no fim de `irq::dispatch`, **depois
  do EOI** e sem nenhum lock da tabela preso. **Nunca preempta** com um
  `SpinLock` simples preso (contador em `sync::preempt`): no mesmo CPU, a
  thread seguinte podia girar para sempre num lock cujo dono não corre. Com
  `IrqSpinLock` o problema nem se põe (as interrupções estão desligadas).
- **Saída e recolha:** uma thread que volta da função de entrada morre; a
  pilha dela é libertada pela próxima decisão do scheduler, fora do lock e
  nunca enquanto ainda se está a correr nela.
- **Sem heap em contexto de interrupção** (revisão do Codex ao #39/#40): a
  fila `ready` e a lista de slots livres das pilhas reservam capacidade em
  contexto de thread (`spawn`, `KernelStack::new`) para todas as threads e
  slots existentes; por isso o caminho de preempção, a recolha de threads
  mortas no fim de uma IRQ e o `wake` chamado por um handler nunca alocam.
- **Ordem dos locks** (do exterior para o interior): `SCHED` → heap →
  espaço do kernel → PMM, e `stack::SLOTS` → heap. `SCHED` nunca é pedido
  com um destes presos. O caminho da troca não aloca (a thread que morre
  vai para um `Option`, não para um `Vec`).
- **Revisto depois do `security-reviewer`:** o contador de preempção passou
  a incrementar *antes* do CAS do `SpinLock`; uma troca cooperativa com um
  lock preso é um `assert!`; o panic handler desliga as interrupções logo à
  entrada (sem preempção durante um panic); `exit` da última thread
  executável é um panic explícito; e acabou o `transmute` do endereço de
  entrada (o trampolim passa o `fn()` diretamente).
- **Um CPU:** o lock do scheduler é largado *antes* da troca, com as
  interrupções ainda desligadas, o que chega num só CPU. O SMP (Fase 9)
  exige filas por CPU e o lock preso durante a troca.
- **Medição:** autoteste no arranque com 2 threads em ping-pong
  (`yield_now`), que mostra os ciclos (TSC) por yield+troca. No QEMU TCG
  os "ciclos" não são de hardware real: o número serve para comparar
  versões, não como valor absoluto.

### D-046 — Filas de espera (`WaitQueue`) sem wake-ups perdidos (2026-11-26, CLAUDE)
`WaitQueue::wait_until(|| condição)` verifica a condição, regista a thread
e bloqueia-a (estado `Blocked`, fora da fila de prontas) **com as
interrupções desligadas**. Num só CPU nada corre entre esses passos, por
isso quem acorda ou corre antes da verificação (a condição já é verdadeira)
ou depois do registo (a thread é acordada): nunca se perde um wake-up. A
condição é sempre verificada de novo depois de acordar (wake-ups espúrios
não fazem mal). `wake_one`/`wake_all` podem ser chamados de handlers de
interrupção e ignoram entradas obsoletas. Se nenhuma outra thread puder
correr, o waiter dorme com `sti; hlt` em vez de girar. SMP (Fase 9): a
verificação e o registo passam a ser feitos sob o lock da fila.
**Revisto depois do `security-reviewer`:** (1) uma thread acordada voltava
com as interrupções **desligadas** (a troca não transporta o RFLAGS): agora
`wait_until` exige IF=1 e nenhum lock à entrada (panic sempre que for mal
usado, não só quando a condição é falsa) e liga sempre as interrupções ao
sair; o autoteste verifica-o. (2) Há uma **thread idle dedicada**, que nunca
está na fila de prontas, nunca bloqueia nem sai: é escolhida quando a thread
atual bloqueia ou sai sem mais nada pronto. Antes, se a thread de arranque
estivesse bloqueada, o `exit` da última thread dava panic.

### D-047 a D-053 — Desenho da Fase 6 (2026-11-26, CLAUDE)
O contrato completo está em `docs/FASE6.md`. Resumo das decisões:
- **D-047** Processos com espaço de endereçamento próprio; metade do kernel
  partilhada (PML4 256–511 copiadas); primeiro 1 MiB de user nunca mapeado;
  `TSS.RSP0` atualizado em cada troca.
- **D-048** Entrada em ring 3 por `iretq` com registos a zero; `swapgs`
  nos stubs vindos de ring 3; exceções de user matam o processo; SMEP,
  SMAP e UMIP ligados antes do primeiro processo.
- **D-049** ABI: `syscall`, número em `rax`, argumentos `rdi rsi rdx r10 r8
  r9`, erros negativos (`E_INVAL` a `E_TOOBIG`); todos os argumentos
  validados antes de qualquer efeito; `sysret` só com RIP canónico de user.
- **D-050** `UserPtr`/`copy_*_user`: intervalo todo na metade de user, sem
  overflow, SMAP aberto só durante a cópia, #PF na cópia dá `E_FAULT` por
  tabela de exceções (nunca panic), copiar uma vez antes de validar.
- **D-051** Handles = índice + geração; direitos `READ WRITE MAP TRANSFER
  DUP`; `handle_dup` só reduz direitos; sem nomes globais.
- **D-052** `/sbin/init` do initrd, ELF64 validado e **copiado** para
  frames novos; recebe só o handle 0 = CONSOLE (`READ|WRITE`); consola de
  bytes (UTF-8 + sequências ESC), escrita parcial, leitura bloqueante.
- **D-053** INPUT: eventos de 24 bytes com `time_ns` monotónico; objeto
  exclusivo (`E_BUSY`); fila de 256 com evento "perdidos"; **fila esvaziada
  na troca de consumidor** (o seguinte não vê teclas do anterior); o handler
  de IRQ publica sem heap e acorda com `WaitQueue::wake_one`.
- **Alinhadas com a D-058** (PR #77): sem `input_open`; o `init` recebe os
  handles e passa-os com `process_spawn`; `handle_info`; direitos com bits
  por tipo; `uid`/`gid` e auditoria preparados; `E_BADSIG` reservado.

### D-054 — Implementação da 6a: SMEP/SMAP/UMIP e `copy_*_user` (2026-11-27, CLAUDE)
- SMEP, SMAP e UMIP são ligados no CR4 **só se o CPUID os reportar**
  (escrever um bit reservado dá #GP); o arranque escreve na consola quais
  ficaram ativos, para um CPU antigo sem SMAP não passar despercebido.
- A cópia é um único `rep movsb` numa rotina em assembly com uma "tabela de
  exceções" de uma entrada: um #PF em ring 0 **exatamente** nessa instrução
  é recuperado saltando para um fixup que devolve erro. Qualquer outro #PF
  do kernel continua a ser fatal.
- `stac`/`clac` rodeiam só a cópia. **Detalhe importante:** o CPU não limpa
  a flag AC ao entrar numa interrupção, por isso `trap_dispatch` faz `clac`
  à entrada; sem isso, um handler que interrompesse uma cópia correria com
  o SMAP desligado. O `iretq` repõe a AC de quem foi interrompido.
- **Revisto depois do `security-reviewer`:** o fixup só se aplica se o
  endereço da falha (CR2) estiver na metade de user e o código de erro não
  tiver `RSVD` (tabelas corrompidas); uma falha do lado do kernel é
  corrupção e continua fatal, em vez de virar um `E_FAULT` silencioso.
- **Invariante (a manter nas fases seguintes):** a metade de baixo de
  qualquer espaço de endereçamento **só tem páginas de user (U=1)**. O SMAP
  só protege páginas com U; uma página de supervisor ali (trampolim de APs,
  mapeamento de identidade, estruturas por processo) ficaria acessível a
  `copy_*_user`. Na 6b, uma auditoria da metade de user verifica isto.
- **Para a 6c:** o `IA32_FMASK` do `syscall` tem de limpar também a **AC**
  (bit 18), além de IF/DF/TF: o ring 3 pode pôr AC=1 com `popf`, e a entrada
  por `syscall` não passa pelo `clac` do dispatch.

### D-055 — Capacidades em vez de só permissões estilo Unix (2026-11-27, CLAUDE)
- **Decisão:** a autoridade no kitty-OS são **handles com direitos**
  (D-018/D-051). Um processo só pode atuar sobre os objetos para os quais
  tem um handle (ficheiro, diretório, rede, ecrã, input, áudio, auditoria),
  e começa **sem nenhum**: quem o cria passa-lhe explicitamente os que deve
  ter. Os UIDs/GIDs e as permissões de ficheiros (Fase 15) continuam a
  existir, mas **só decidem que handles uma sessão recebe** (por exemplo, o
  VFS recusa `open_at` num ficheiro de outro utilizador). Não há um UID 0
  que salte as verificações: "admin" é uma sessão que recebeu certos
  handles (`AUDIT`, gestão de contas) depois de autenticada.
- **Porquê:**
  - **Autoridade ambiente:** no Unix, qualquer programa do utilizador pode
    abrir todos os ficheiros desse utilizador e falar com a rede. Um jogo
    comprometido lê as chaves SSH. Com capacidades, o jogo só tem o ecrã,
    o input e a sua pasta.
  - **Confused deputy:** um serviço com privilégios que abre um caminho a
    pedido de outro pode ser enganado a usar os seus próprios direitos. Com
    handles, quem pede passa o handle, e o serviço usa só esse.
  - **Menor privilégio por defeito**, que é o que precisam o sandbox das
    apps (Fase 15) e os manifestos do `kpkg` (Fase 18).
  - **Auditável:** a autoridade de um processo é a sua tabela de handles,
    uma lista finita que se pode inspecionar e registar.
- **Custo:** as syscalls e o IPC têm de nascer assim (D-058); adaptar
  programas pensados para POSIX dá mais trabalho.

### D-056 — Criptografia feita de raiz, educativa e não auditada (2026-11-27, CLAUDE)
- **Decisão:** SHA-256, ChaCha20-Poly1305, Ed25519, Argon2id e o CSPRNG
  são implementados por nós em `kernel/src/crypto` (Fase 16), sem crates
  externos (mantém-se a regra dos crates permitidos). O módulo e a
  documentação dizem sempre **"educativa, não auditada"**.
- **Regras obrigatórias:**
  - passar os **vetores de teste oficiais**: RFC 8439 (ChaCha20-Poly1305),
    RFC 8032 (Ed25519, incluindo as verificações de maleabilidade: `S < L`
    e pontos inválidos recusados), NIST FIPS 180-4 / CAVP (SHA-256) e
    RFC 9106 (Argon2id). Os testes correm na CI no host e no arranque;
  - **tempo constante** para tudo o que toca em segredos: comparação de
    tags e hashes sem saída antecipada, sem ramos nem índices de tabelas
    que dependam de dados secretos, aritmética de campo do Ed25519 sem
    ramos. A revisão do red team procura isto de propósito;
  - **nunca reutilizar um nonce** com a mesma chave (o disco usa nonces
    derivados de forma única por bloco e versão);
  - segredos apagados da memória quando deixam de ser precisos, com
    escritas que o compilador não pode eliminar;
  - sem `unsafe` em `crypto/` (o acesso a RDRAND/RDSEED fica em `arch/`).
- **Porquê:** o objetivo do projeto é aprender, e implementar estas
  primitivas ensina exatamente onde costumam falhar. **Mas** crypto caseira
  não substitui bibliotecas auditadas: por isso o rótulo é obrigatório e o
  modelo de ameaça (SECURITY.md) avisa para não guardar dados que precisem
  mesmo de proteção.

### D-057 — Firewall no kernel, IDS em user space (2026-11-27, CLAUDE)
- **Decisão:** o **firewall** (Fase 17) fica no kernel, em
  `kernel/src/firewall`, e a stack de rede chama-o em pontos fixos
  (entrada, saída, novo socket, nova ligação). O **IDS** é um processo
  de user space que recebe metadados e cópias limitadas dos pacotes, e
  fala com o firewall por um handle `FIREWALL` com direitos limitados.
- **Porquê:**
  - **Aplicação** (enforcement) tem de estar no caminho de cada pacote e
    fora do alcance dos processos: se o firewall estivesse em user space,
    matar ou comprometer esse processo desligava a proteção. As regras são
    simples (tuplos por processo, porta e endereço), por isso o código no
    kernel é pequeno e rápido.
  - **Deteção** é o contrário: muito parsing de dados hostis e heurísticas
    que mudam. Em user space, um bug no IDS faz crashar só o IDS, não o
    kernel, e pode ser atualizado e testado como qualquer programa.
  - O handle do IDS só tem o direito de **acrescentar regras de bloqueio
    temporárias**; nunca abre portas nem apaga regras do administrador.
    Assim, um IDS comprometido não consegue abrir o firewall.
- Regras por processo funcionam porque um socket é um objeto do kernel
  criado a partir de um handle `NET` com direitos (`CONNECT`, `LISTEN`,
  `BIND_LOW_PORT`…): o firewall sabe sempre a que processo pertence.

### D-058 — Fases 6 e 12 "capability-first" (2026-11-27, CLAUDE)
Ajusta o contrato da Fase 6 (`docs/FASE6.md`, D-049, D-051, D-053) e o
desenho da Fase 12, para a Fase 15 não obrigar a refazer as syscalls.
- **Regra da ABI:** toda a syscall com efeito fora do próprio processo
  recebe um handle como primeiro argumento. Só não recebem handle:
  `exit`, `yield`, `clock_now`, `random_fill` e as operações sobre a
  própria tabela de handles (`handle_close`, `handle_dup`, `handle_info`).
  Não há nomes nem caminhos globais.
- **Direitos (`u32`):** bits 0–15 genéricos (`READ`, `WRITE`, `MAP`,
  `TRANSFER`, `DUP`, `EXEC`, reservados os restantes); bits 16–31
  **específicos de cada tipo** de objeto (por exemplo `NET_CONNECT`,
  `NET_LISTEN`, `FW_ADD_BLOCK`, `AUDIT_READ`). Novos tipos não mudam a ABI.
- **`handle_info(h) -> (tipo, direitos)`** desde a 6c, para um processo
  saber o que tem sem tentar e falhar.
- **`process_spawn(imagem, handles, n)`** é a única forma de criar um
  processo e de lhe dar autoridade: a imagem é um handle de ficheiro com
  `EXEC`; `handles` é uma lista de pares (handle, direitos), copiados com
  direitos iguais ou menores. Um processo novo não herda nada por omissão.
- **INPUT e DISPLAY deixam de ter syscalls de "abrir":** os objetos são
  criados no arranque e o kernel dá os handles ao `init` (PID 1), que os
  passa ao compositor com `process_spawn`. Substitui o `input_open()` da
  D-053: a exclusividade vem de existir um só handle sem `DUP`; o resto da
  D-053 (fila, perda, esvaziar ao fechar) mantém-se. `display_map(h)`
  exige `MAP`.
- **Ficheiros:** `open_at(dir_handle, caminho, direitos) -> h`, sempre
  relativo a um diretório que o processo tem; `..` não sai do diretório do
  handle (o VFS do Codex recusa). O `init` recebe um handle `READ` para a
  raiz do initrd.
- **Canais (Fase 12):** transferir um handle numa mensagem exige
  `TRANSFER`, retira-o ao emissor (só fica com uma cópia se tiver `DUP` e
  a pedir), e os direitos só podem diminuir.
- **Preparação da Fase 15:** o processo tem `uid`/`gid` (0 = "sistema" até
  lá) e as syscalls sensíveis chamam `audit::record` (sem efeito até à
  Fase 15). **Preparação da Fase 16:** o código de erro `-11 E_BADSIG`
  fica reservado já, para o ELF loader recusar programas não assinados.
- **O `docs/FASE6.md` está no PR #52, ainda sem merge:** é alinhado com esta
  decisão no próprio #52.

### D-059 — Red team vs blue team (2026-11-27, CLAUDE)
- **Decisão:** a partir da Fase 6, cada fase concluída acaba com uma ronda
  de ataques cruzados (o Claude ataca a área do Codex e vice-versa), com as
  regras em `docs/REDTEAM.md`. Cada falha tem um PoC que corre só no QEMU,
  em `tests/security/redteam/`, e uma issue `vulnerabilidade`.
- **Exceção à regra das áreas:** `tests/security/redteam/` é partilhada,
  mas só para acrescentar o PoC das falhas que o próprio encontrou. O
  runner e a CI continuam a ser do Codex.
- **CI verde com falhas conhecidas:** cada PoC tem o estado `aberta` ou
  `corrigida` num manifesto; com `aberta`, a CI espera que o PoC falhe
  (xfail), e a correção muda-o para `corrigida`.
- **Porquê:** quem escreve o código tem os mesmos pontos cegos quando o
  revê. Um atacante diferente, com incentivo para encontrar falhas, vê
  outras coisas. Os PoCs transformam cada falha num teste permanente.

### D-137 — Camada de registos 16550A sem espera ativa (2026-11-26, CODEX)

`kitty-uart` usa exclusivamente `kitty-hal::PortBlock`. Configura 8N1
com um divisor diferente de zero. Limpa DLAB antes de escrever IER e
volta ao banco de dados após programar o divisor. Se a configuração
falhar, as operações de dados ficam indisponíveis até nova configuração
completa. Cada operação de dados consulta o LSR uma vez e transfere no
máximo um byte. As flags da receção são preservadas quando a transmissão
consulta o LSR. Um *overrun* isolado preserva o byte mais antigo na FIFO.

A D-009 conserva a função da consola de arranque. A integração com
portas reais exige uma concessão exclusiva e um contrato de interrupções.

### D-134 — Repetir a preparação do Limine quando o transporte falha (2026-11-26, CODEX)

O `xtask` tenta o `git fetch` até três vezes, com esperas de um e dois
segundos entre tentativas. O Git pode abandonar ligações HTTP que
transferem menos de um byte por segundo durante vinte segundos.
O checkout é sempre feito pelo commit fixo da D-004. O marcador
de cache só é escrito depois de o checkout passar.

### D-113 — Comparação visual da primeira linha de arranque (2026-11-26, CODEX)

`cargo xtask test-visual` espera pela confirmação de arranque na porta
série e obtém o framebuffer com `screendump` do QEMU. A referência
contém a primeira linha de 304 × 16 píxeis. A comparação ignora o
conteúdo fora dessa região, onde aparecem valores dependentes do
firmware e do build. O leitor PPM verifica dimensões e comprimento
usando aritmética verificada. Em caso de diferença, o relatório
identifica a primeira coordenada e preserva a captura.

### D-114 — Medir o arranque pelo marcador da porta série (2026-11-26, CODEX)

`cargo xtask bench-boot` usa o relógio monotónico do host de antes do
`spawn` até o leitor receber a linha de arranque completa. O leitor
em separado mede a entrega da linha. A preparação do ELF e da imagem e
o intervalo de polling da saída do QEMU ficam fora da medição.
Cada amostra exige o código de sucesso do kernel. O relatório usa a
mediana de sete amostras depois de um arranque de aquecimento.

### D-115 — Comparar benchmarks com a base do PR no mesmo runner (2026-11-26, CODEX)

O job de benchmark compila o ELF da base do PR com `qemu-exit`. O
mesmo xtask mede esse ELF e o candidato em BIOS/release, com as mesmas
versões de QEMU e Limine. Uma subida de pelo menos 25% e 50 ms na
mediana produz um aviso no GitHub. A condição dupla separa variações
pequenas de uma regressão a investigar. Erros de preparação ou de
arranque fazem o job falhar.
### D-106 — Descodificação MADT sobre bytes imutáveis (2026-11-25, CODEX)

`kitty-acpi` verifica a assinatura, o comprimento declarado (limite de
64 KiB) e a soma de verificação antes de percorrer a MADT. Descodifica
registos I/O APIC, overrides de IRQ ISA e o override de endereço do Local
APIC. Rejeita campos reservados nos registos usados e definições repetidas
do mesmo ID de I/O APIC, fonte ISA ou endereço alternativo do Local APIC.
Avança sobre os outros tipos apenas depois de validar os limites do
registo. Sem alocação no parser.

A descoberta e o mapeamento de firmware pertencem ao núcleo (#18).
Endereços físicos descodificados precisam da capacidade de MMIO do
núcleo. O driver deve determinar o número de entradas de cada I/O APIC e
validar os intervalos GSI antes de programar qualquer rota.

O workspace separado `fuzz/` usa `libfuzzer-sys` e `cargo-fuzz`
só no host. A CI verifica a lógica com Miri e corre AddressSanitizer
tanto sobre bytes brutos como sobre registos dentro de um cabeçalho
com soma válida, para exercitar a lógica após essa verificação.

### D-122 — Resolver as rotas NMI do Local APIC por CPU (2026-11-26, CODEX)

Os registos MADT tipo 0 ligam o ID de um xAPIC ativo ao UID ACPI do seu
processador. Os registos tipo 4 usam esse UID ou `0xff` para indicar todos
os processadores. `local_nmis` resolve separadamente LINT0 e LINT1, valida
a polaridade e o modo de disparo e rejeita configurações contraditórias.
As flags conformes são interpretadas como ativo alto, disparo por flanco.
UIDs ou IDs repetidos entre processadores ativos tornam a tabela ambígua.

Uma entrada de NMI do I/O APIC ou x2APIC exige uma política própria. O
pedido de rotas xAPIC devolve erro nestes casos para que a inicialização
possa preservar o encaminhamento existente. [ACPI 6.6, §§5.2.12.2,
5.2.12.6–7 e 5.2.12.13](https://uefi.org/specs/ACPI/6.6/05_ACPI_Software_Programming_Model.html#multiple-apic-description-table-madt)

### D-107 — Programar rotas I/O APIC com a entrada mascarada (2026-11-25, CODEX)

O driver recebe um `RegisterBlock` exclusivo. Escreve o índice de 8 bits
em IOREGSEL (offset `0x00`) e acede ao registo de 32 bits em IOWIN (offset
`0x10`). A versão define quantas entradas cabem na tabela. Cada entrada
ocupa dois índices consecutivos a partir de `0x10`. O par seletor/janela
requer exclusão mútua por dispositivo.

Antes de escrever a metade alta (destino) e depois a baixa (vetor,
polaridade e trigger), o driver confirma a máscara da rota anterior.
Se houver entrega em curso ou Remote IRR, mantém a máscara e espera
que o dono do handler trate a interrupção antiga antes de voltar a
tentar. O driver confirma por leitura os campos da rota nova e só
permite desmascará-la após uma configuração completa.

O núcleo fornece o mapeamento UC e valida a topologia antes da mudança de
controlador (#18). A ligação futura confirma que o destino é um APIC ID
válido, que os intervalos GSI não se sobrepõem e que o handler está
instalado antes de desmascarar.

### D-121 — Programar o timer do Local APIC com a entrada mascarada (2026-11-26, CODEX)

O driver acede a registos de 32 bits por um `RegisterBlock` xAPIC UC do
CPU em execução. Lê a revisão e o limite da tabela LVT em `0x030` e obtém
o destino físico unicast em `0x020`. Ativa a entrega em `0x0f0` com o vetor
espúrio `0xff` e difusão de EOI. Antes de ativar, verifica as entradas LVT
presentes na revisão. Aceita entradas mascaradas e LINT já configurado
para NMI. O controlador confirma as fontes e o estado do PIC antes da
transição. Para vetores de dispositivo, escreve zero em `0x0b0` depois
de o handler devolver. Um vetor espúrio dispensa EOI.

O timer mascara a sua entrada LVT (`0x320`) e escreve zero na contagem
inicial (`0x380`) antes de mudar o divisor (`0x3e0`) e o modo. O divisor
usa os bits 0, 1 e 3. O driver confirma por leitura o divisor, o modo e
o vetor. A contagem inicial de 32 bits é positiva e `0x390` devolve os
ticks restantes após divisão. A calibração pode observar a contagem
enquanto a entrada está mascarada. O modo periódico recarrega a contagem
ao expirar. O chamador instala o handler antes de desmascarar e trata
eventuais interrupções já aceites pelo CPU quando pára o timer.

[Intel SDM, vol. 3A, §§12.4.8, 12.5.4 e 12.8.5](https://cdrdv2-public.intel.com/835754/253668-sdm-vol-3a.pdf)

### D-138 — Ligar o controlador APIC no arranque (2026-11-26, CODEX)

A feature `xapic` prepara o I/O APIC e o LAPIC pelas capacidades do
núcleo e instala `InterruptController` antes dos restantes dispositivos.
Os overrides ISA precedem as rotas por identidade. Uma GSI tem um único
dono. São recusadas rotas especiais ativas, intervalos sobrepostos,
NMI em LINT0 e NMI de nível em LINT1. O LAPIC é ativado antes de
configurar NMI e os bancos ISR e IRR têm de estar vazios.
### D-044 — `unsafe` permitido em `sched/` (2026-11-26, CLAUDE)
Trocar de pilha (chamar `arch::x86_64::context::switch`) e voltar a fazer
de um endereço um `fn()` não se consegue em Rust seguro, e o scheduler é o
único dono dessas operações. Tal como o `sync/` (D-008), o `sched/` entra na
lista de módulos com `#[allow(unsafe_code)]`. Cada bloco tem `// SAFETY:` e
está em `docs/UNSAFE.md`.

### D-045 — Threads do kernel e scheduler preemptivo round-robin (2026-11-26, CLAUDE)
- **Troca de contexto mínima** (`context.rs`): guarda os 6 registos
  callee-saved e o RSP, carrega o RSP da outra thread e faz `ret` para
  dentro dela (14 instruções). Os caller-saved já são guardados pelo
  compilador à volta da chamada; o kernel não usa SSE (sem estado de FPU);
  a troca é sempre feita com interrupções desligadas. Uma thread parada é
  só o seu RSP.
- **Pilhas** (`mm/stack.rs`): slots de 64 KiB na região
  `0xFFFF_E000_0000_0000`, com 32 KiB de pilha RW+NX, **página de guarda**
  por baixo e espaço por mapear por cima; slots reutilizados; frames limpos
  pelo PMM ao libertar.
- **Preempção:** o timer chama `sched::tick()`, que só marca um pedido
  (atómico, sem lock). A troca acontece no fim de `irq::dispatch`, **depois
  do EOI** e sem nenhum lock da tabela preso. **Nunca preempta** com um
  `SpinLock` simples preso (contador em `sync::preempt`): no mesmo CPU, a
  thread seguinte podia girar para sempre num lock cujo dono não corre. Com
  `IrqSpinLock` o problema nem se põe (as interrupções estão desligadas).
- **Saída e recolha:** uma thread que volta da função de entrada morre; a
  pilha dela é libertada pela próxima decisão do scheduler, fora do lock e
  nunca enquanto ainda se está a correr nela.
- **Sem heap em contexto de interrupção** (revisão do Codex ao #39/#40): a
  fila `ready` e a lista de slots livres das pilhas reservam capacidade em
  contexto de thread (`spawn`, `KernelStack::new`) para todas as threads e
  slots existentes; por isso o caminho de preempção, a recolha de threads
  mortas no fim de uma IRQ e o `wake` chamado por um handler nunca alocam.
- **Ordem dos locks** (do exterior para o interior): `SCHED` → heap →
  espaço do kernel → PMM, e `stack::SLOTS` → heap. `SCHED` nunca é pedido
  com um destes presos. O caminho da troca não aloca (a thread que morre
  vai para um `Option`, não para um `Vec`).
- **Revisto depois do `security-reviewer`:** o contador de preempção passou
  a incrementar *antes* do CAS do `SpinLock`; uma troca cooperativa com um
  lock preso é um `assert!`; o panic handler desliga as interrupções logo à
  entrada (sem preempção durante um panic); `exit` da última thread
  executável é um panic explícito; e acabou o `transmute` do endereço de
  entrada (o trampolim passa o `fn()` diretamente).
- **Um CPU:** o lock do scheduler é largado *antes* da troca, com as
  interrupções ainda desligadas, o que chega num só CPU. O SMP (Fase 9)
  exige filas por CPU e o lock preso durante a troca.
- **Medição:** autoteste no arranque com 2 threads em ping-pong
  (`yield_now`), que mostra os ciclos (TSC) por yield+troca. No QEMU TCG
  os "ciclos" não são de hardware real: o número serve para comparar
  versões, não como valor absoluto.
### D-105 — PIT legado em modo periódico (2026-11-25, CODEX)

O crate `kitty-pit` programa o canal 0 do PIT 8254 em modo 2 através de
`PortBlock`. Os divisores válidos são 2–65 536. O valor máximo usa a
codificação de 16 bits a zero prevista pelo hardware. Um tipo validado
permite calcular o período antes de escrever nas portas e preservar
a razão exata divisor/frequência nominal para contabilizar tempo.

A programação faz-se com IRQ0 mascarado. Se uma escrita falhar mantém-se a
linha mascarada até uma configuração completa. O driver fica disponível
para integração quando houver um consumidor de ticks no kernel.

### D-120 — Parar o PIT antes da transferência do IRQ0 (2026-11-26, CODEX)

`Pit::stop` escreve o controlo do canal 0 em modo 0 e deixa-o à espera
de um novo contador. Antes da paragem, o núcleo mascara IRQ0 e trata
interrupções que o PIC já tenha registado. A CI verifica a cadeia de
entrega através do autoteste do #15, que exige dois IRQ0 depois de
programar o modo periódico.

### D-128 — Ligar o PIT legado ao scheduler (2026-11-26, CODEX)

O driver programa o canal 0 com uma frequência pedida de 100 Hz e
regista a linha ISA 0 depois de obter as portas e configurar o período.
O handler pede preempção através de `sched::tick()`. O núcleo decide
a troca de thread após o EOI.

Os autotestes do núcleo que programam o PIT têm o seu próprio registo
de IRQ0. O novo autoteste usa o driver do arranque e verifica duas
trocas de contexto durante a execução de uma thread ocupada.

### D-151 — Tic do scheduler pelo LAPIC com referência PIT (2026-11-27, CODEX)

A opção `lapic-scheduler-timer` calibra o contador local com IRQ0 e a entrada
LAPIC mascarados. Mede dois períodos do PIT a cerca de 200 Hz, limita o
número de leituras e repete medições inconsistentes até três tentativas.
Com uma medição válida, usa o temporizador LAPIC em modo periódico a 100 Hz
no CPU de arranque. O PIT continua disponível para o scheduler quando o
LAPIC está indisponível ou a calibração não é fiável.
### D-117 — Descodificar o modo base do rato PS/2 (2026-11-26, CODEX)

O rato em modo base envia um cabeçalho e dois bytes de deslocamento.
O bit 3 do cabeçalho indica a posição esperada do início. Os bits de
sinal completam valores de movimento com nove bits, e o eixo Y é
invertido para coordenadas de ecrã. Um overflow deixa apenas esse
eixo sem movimento válido e preserva os botões do relatório.

O decoder espera exclusivamente bytes AUX do modo de três bytes,
depois do tratamento das respostas de comandos. Um erro de
transporte descarta o pacote parcial. Para retomar, o transporte
estabelece a fronteira do pacote seguinte.

### D-103 — Transporte i8042 através de `PortBlock` (2026-11-25, CODEX)
O crate interno `kitty-i8042` usa `kitty-hal` para configurar o teclado
em Set 2 sem tradução. Mantém as IRQs do controlador desligadas até
confirmar o modo do teclado e limita a espera e os reenvios. A leitura
em interrupção recolhe um byte por chamada, com a origem e o resultado
da validação de paridade e timeout.

O transporte é partilhável com a futura porta auxiliar. O descodificador
do teclado recebe só bytes validados da sua porta e pode limpar o estado
quando o controlador sinaliza uma perda.

### D-104 — Fila limitada para o teclado PS/2 em IRQ1 (2026-11-25, CODEX)
O handler recolhe um byte por IRQ e guarda as teclas descodificadas numa
fila de 64 eventos. Um erro do teclado ou uma fila cheia gera `Lost` antes
dos eventos seguintes, para que o consumidor limpe teclas que julgava
premidas. A porta auxiliar segue um percurso distinto.

A fila mantém o trabalho em interrupção limitado e usa memória fixa. O
teste QEMU envia uma tecla normal e uma estendida e valida as pressões e
libertações pela saída série de um build de teste.

### D-118 — Respostas AUX e recuperação do teclado no i8042 (2026-11-26, CODEX)

O mesmo bloco de portas serve o teclado e o rato. Durante a preparação,
o driver fecha as portas e drena a saída. Reencaminha cada comando do
rato com `0xD4` e aceita apenas respostas com o bit AUX. Confirma o
ID padrão zero antes de habilitar a produção de relatórios e o IRQ12.

O modo de teclado preparado antes da configuração AUX serve de
fallback. O driver desativa a porta AUX, drena dados e repõe a
configuração anterior. Uma falha na reposição é comunicada a quem
regista as linhas ISA, para que as mantenha mascaradas.

### D-119 — Fila PS/2 partilhada e validação em IRQ12 (2026-11-26, CODEX)

IRQ1 e IRQ12 partilham o controlador. O estado do i8042 decide se cada
byte vai para o Set 2 ou para o descodificador do rato. A fila de
64 entradas conserva a ordem de conclusão dos eventos. Uma perda
descarta entradas anteriores e publica `Lost` para o consumidor
limpar o estado de teclas e botões.

Se a origem AUX e a posição do byte corrompido forem conhecidas,
o descodificador conta e descarta os restantes bytes desse pacote.
Quando a posição deixa de ser conhecida, a leitura de relatórios
fica suspensa até nova configuração. O teste QEMU verifica que
o deslocamento e ambos os estados do botão chegam pelo handler de IRQ12.
### D-133 — Traduzir teclas ISO PT-PT para a consola (2026-11-26, CODEX)

`PortugueseKeyboard` aplica modificadores e teclas mortas às posições
físicas PS/2. Produz sequências completas de até oito bytes, sem heap.
O código de edição usa o formato da secção 6 do PR #52. Um evento de
perda repõe todo o estado do layout para evitar manter modificadores
ou combinações de acentos depois de uma sequência incompleta.

### D-140 — Descodificar snapshots de configuração PCI (2026-11-26, CODEX)

`kitty-pci` exige um cabeçalho completo de 64 bytes para os layouts 0 e
1. Interpreta os campos little-endian e conserva os BARs em bruto. A
lista de capacidades convencional só é seguida quando o estado a
anuncia. Os links ficam limitados a `0x40`–`0xfc`, alinhados a quatro
bytes e dentro do slice. Um mapa de bits impede voltar ao mesmo offset.
O descodificador usa Rust seguro, sem alocação nem dependências. A
obtenção do snapshot e a validação de recursos ficam na futura camada
de acesso à configuração PCI.

### D-124 — Verificar preempção, espera e pilhas de threads na CI (2026-11-26, CODEX)

O arranque normal verifica os autotestes do scheduler cooperativo e da
fila de espera. O cenário `selftest-preempt` exige que threads ocupadas
progridam com ticks de hardware e que uma interrupção acorde a thread
que espera enquanto o CPU está em idle.

O cenário `selftest-thread-stack-overflow` exige o código de saída de
panic e o relatório #DF na pilha IST depois dos autotestes do scheduler.
Cada cenário guarda um log série em BIOS e UEFI, em debug e release.

### D-136 — Amostrar os ciclos do scheduler em arranques QEMU (2026-11-26, CODEX)

`bench-scheduler` reutiliza a captura série e o código de saída do teste
de arranque. Recolhe o valor `rdtsc` já medido pelo autoteste cooperativo
do kernel, descarta o primeiro arranque e resume as sete amostras
seguintes. O teste do parser corre no host e em Miri. A medição em TCG
fica disponível para recolha explícita, sem limiar de regressão na CI.

### D-129 — Limitar e validar as linhas da shell (2026-11-26, CODEX)

O parser recebe até 1 024 bytes de UTF-8 e guarda até 16 palavras num
buffer de capacidade fixa. As aspas e escapes preservam espaços e
argumentos vazios. A validação recusa controlos fora da tabulação e
linhas com delimitadores incompletos antes de executar um comando.
`help` e `echo` escrevem num destino `fmt::Write` concedido pelo
chamador. A biblioteca pode ser testada no host e em Miri.

### D-130 — Editar linhas em fronteiras UTF-8 (2026-11-26, CODEX)

`LineBuffer` conserva até 1 024 bytes de texto e um cursor num
offset de carácter válido. Inserção e remoção preservam os bytes
dos restantes caracteres. Uma inserção acima do limite ou com um
controlo recusado deixa a edição disponível. O parser recebe o
slice utilizado da linha quando o comando é submetido.

### D-131 — Descodificar o fluxo de entrada da consola (2026-11-26, CODEX)

`ShellSession` mantém o estado da descodificação e da edição entre
leituras. Usa o formato proposto na secção 6 do PR #52. Lê UTF-8 e as
sequências de edição byte a byte num buffer de até quatro bytes. A
apresentação recebe o estado do editor e os eventos de edição, envio
e cancelamento. Enter consome a linha antes de escrever o resultado,
para que uma falha de escrita deixe a sessão pronta para outra linha.

### D-108 — Formato USTAR só de leitura para o initrd (2026-11-25, CODEX)

O initrd usa registos de 512 bytes, cabeçalhos USTAR com soma de
verificação e campos de tamanho em octal. O parser aceita ficheiros
regulares, incluindo o tipo 7 com a semântica de ficheiro regular,
e diretórios. Os dados de um ficheiro são emprestados ao consumidor com
o comprimento exato. Os metadados de proprietário e modo ficam fora
da interpretação do formato inicial.

Todos os cabeçalhos passam pela validação antes de devolver o arquivo.
A política do initrd exige diretórios com tamanho zero, campos de nome e
prefixo preenchidos com zeros após um NUL, dois blocos de fim a zero e
padding final a zero. A validação conta as entradas para dimensionar o
índice do VFS.
Caminhos UTF-8 podem começar com `./`. O resultado canónico exclui
componentes vazias, `.` interiores e `..`. Tipos especiais, links e
cabeçalhos de extensão são recusados. A montagem no VFS valida conflitos
entre nomes. O acesso às páginas do módulo é tratado na #22.

[POSIX.1-2024, formato USTAR](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/pax.html#tag_20_94_13_06)

### D-109 — Índice inicial do VFS sobre o initrd (2026-11-25, CODEX)

A primeira raiz só de leitura mantém uma entrada de índice por cabeçalho
USTAR e empresta os dados do módulo. A montagem valida o arquivo completo
e ordena as entradas pela sequência de componentes do caminho. Entradas
com o mesmo caminho ficam adjacentes. Um ficheiro que seja prefixo de
outro caminho fica imediatamente antes do primeiro descendente. A
montagem recusa ambos os conflitos antes de disponibilizar a raiz.

A pesquisa usa busca binária. Os nomes com um prefixo comum formam um
intervalo pelo qual se listam os filhos de um diretório, incluindo os
implícitos. O índice aceita até 65 536 cabeçalhos. O VFS usa a contagem
da validação USTAR para fazer uma reserva de memória falível antes de
preencher o índice. A leitura por offset copia apenas bytes do ficheiro
para um buffer já validado.

### D-110 — Superfícies BGRA8888 seguras em user space (2026-11-25, CODEX)

`kitty-gfx` recebe slices separados para leitura e escrita exclusiva.
O layout BGRA8888 usa quatro bytes por píxel, com pitch explícito por
linha. A validação da geometria limita todos os acessos até ao último
píxel visível. Primitivas aceitam coordenadas com sinal e recortam
antes de escrever. O blit preserva a posição relativa dos píxeis ao
recortar as duas superfícies e copia o alfa sem o misturar.

As linhas avançam pelo eixo principal, com o passo inicial calculado
no recorte para manter o arredondamento dos mesmos píxeis. O buffer
permanece em memória de user space. O formato do framebuffer do
dispositivo será tratado na apresentação depois de concedido DISPLAY.

### D-111 — Apresentação explícita a partir do buffer de desenho (2026-11-25, CODEX)

`DoubleBuffer` mantém duas superfícies independentes com as mesmas
dimensões e pitches próprios. O desenho só altera o buffer traseiro.
A apresentação copia toda a área visível ou apenas o retângulo pedido.
A biblioteca reutiliza o recorte do blit e preserva o padding. O par
de empréstimos mutáveis garante acesso exclusivo a cada buffer.

### D-112 — Fonte bitmap original e atlas de glifos (2026-11-25, CODEX)

O atlas aceita glifos de dimensões fixas com linhas de bits em ordem
MSB primeiro. A validação calcula o comprimento do glifo e exige
registos completos. Cada vista `Glyph` empresta os bytes desse glifo.
O desenho usa o mesmo recorte das primitivas gráficas e escreve só os
bits ativos.

A fonte inicial de 5 × 7 foi desenhada para o kitty-OS e tem os 95
caracteres ASCII imprimíveis. O texto usa uma célula de 6 × 8, que deixa
um píxel para espaçamento. Outros caracteres usam `?` até haver fontes
e mapeamentos com mais caracteres.

### D-125 — Limitar as regiões alteradas de um frame (2026-11-26, CODEX)

`Damage` recorta as regiões às dimensões da superfície e agrupa as
sobreposições. Guarda até 16 retângulos numa lista de capacidade fixa.
Se faltar espaço, marca todo o frame. Assim, a memória fica limitada
e o compositor conserva todas as zonas que precisa de redesenhar.

O compositor recompõe cada região antes de chamar `present_damage`.
A apresentação rejeita dimensões diferentes e limpa a lista só depois
de copiar todas as regiões.

### D-126 — Compor camadas BGRA8888 com alfa direto (2026-11-26, CODEX)

`Canvas::blend` usa a mesma geometria de recorte que `blit`. A mistura
source-over usa aritmética inteira e divide os canais pela soma dos
pesos antes de arredondar o alfa final. A operação interpreta diretamente
os canais guardados em BGRA8888. `blit` continua a fazer a cópia integral
dos bytes para as operações de apresentação.

### D-127 — Recompor o cursor dentro das regiões alteradas (2026-11-26, CODEX)

O cursor empresta uma imagem BGRA8888 e valida o ponto ativo dentro
dela. O movimento limita esse ponto ao ecrã e regista os dois limites
da imagem em `Damage`. O desenho aplica source-over dentro da
interseção do cursor com cada região recomposta. A região antiga
volta a mostrar o fundo ou a janela que estava por baixo.

### D-139 — Manter a geometria das janelas numa pilha limitada (2026-11-26, CODEX)

A pilha do compositor guarda até 32 identificadores únicos e a geometria
correspondente. A seleção começa no topo e converte a posição absoluta
em coordenadas locais. O desenho percorre a ordem inversa da seleção.
A pilha usa o mesmo `Damage` que o cursor e a apresentação. Ao subir uma
janela, regista apenas as interseções com as camadas ultrapassadas.
Mover e remover exigem recompor os limites visíveis afetados, incluindo
as camadas subjacentes visíveis através de regiões transparentes.

### D-116 — Empacotar initrd opcional na ESP e na ISO (2026-11-26, CODEX)

`xtask --initrd` lê um arquivo regular entre 1 byte e 128 MiB, o limite
que o núcleo usa para receber o módulo em `docs/INTERFACES.md`.
Valida-o com o VFS antes de regenerar o meio de arranque e usa os mesmos
bytes para escrever `/boot/initrd.tar`. A configuração do Limine associa
a marca `kitty-initrd` ao módulo.

Em complemento à D-016, o xtask pode usar crates por caminho do próprio
workspace para partilhar a validação com o núcleo. O carregador do
initrd depende de `kitty-vfs` e a política sobre crates externos da
D-016 aplica-se à ferramenta.

### D-123 — Publicar a raiz do initrd após validar o arquivo (2026-11-26, CODEX)

`devices::init` monta `Platform::initrd` depois de o heap estar pronto.
O VFS valida todo o USTAR e o índice antes de guardar a raiz. Os dados
dos ficheiros permanecem nas páginas só de leitura reservadas pelo
núcleo. Um arquivo recusado deixa a raiz indisponível e o arranque
continua com a razão na consola série.

O `xtask test-initrd` verifica um ficheiro conhecido, uma imagem em que
o checksum do cabeçalho é inválido e a ausência de módulo. Os ensaios
usam meios de arranque próprios em `build/initrd-tests/`. O comando
normal `--initrd` valida o arquivo no host antes de preparar o meio.

### D-062 — Ecrã de arranque por lease do framebuffer; contrato do DISPLAY (2026-11-28, CLAUDE)
- **Lease em vez de acesso partilhado (#87):** `console::lend_framebuffer()` **tira** o `FrameBuffer` à consola e entrega-o, dentro de uma `FramebufferLease`, a quem o pediu. O `Drop` devolve-o.
  - **Porquê não desenhar sob o lock da consola:** é um `IrqSpinLock`, e desenhar um quadro com as interrupções desligadas atrasava o timer e o teclado.
  - **Porquê não dar um ponteiro:** a lease entrega um `&mut [u8]` com geometria validada, por isso o código de splash é Rust seguro e não consegue escrever fora do framebuffer.
- **Mensagens durante a lease:** vão para a série e para um buffer de 16 KiB, **reservado no momento do empréstimo**. Escrever nele nunca aloca, porque o `kprintln` pode correr num handler de IRQ.
- **Thread própria:** o splash corre numa thread criada logo depois de ligar as interrupções, porque é o primeiro ponto com ecrã e relógio ao mesmo tempo. Isto cumpre "nunca atrasar o arranque".
- **Relógio:** `time::monotonic_ms` = ticks × 1000 / Hz. O driver do timer regista a frequência (`set_tick_rate`). Sem timer, a resposta é `None` e nunca um valor inventado.
- **Limite conhecido:** um pânico durante a lease só aparece na série.
- **Revisto depois do `security-reviewer`:**
  - a devolução do ecrã redesenha fora do lock da consola e só o último ecrã de texto (antes, centenas de scrolls corriam com IF = 0);
  - o `sleep_ms` recusa ser chamado com as interrupções desligadas ou com um spinlock preso;
  - o tempo 0 é o momento do `set_tick_rate`;
  - o autoteste distingue "sem ecrã" de "ecrã emprestado";
  - o contrato do DISPLAY passa a ter: `E_BUSY` para mover um DISPLAY mapeado e com uma lease ativa; o intervalo inteiro dentro da entrada FRAMEBUFFER; PTEs imutáveis e registadas; e o ecrã limpo antes de cada mapeamento.
- **DISPLAY (#74):**
  - um objeto único, cujo handle não tem `DUP` e só pode passar de dono por `SPAWN_MOVE`;
  - mapeado WC + NX, sem `OWNED`;
  - a geometria vem do núcleo;
  - desmapeado quando o handle fecha;
  - a consola recupera o ecrã limpo.

  A implementação vem depois da 6c.

### D-157 — Arte do sistema num crate próprio, em índices de paleta (2026-11-27, CLAUDE)

A identidade visual (paleta de 16 cores, Pantufa, animação de arranque)
fica em `art/pantufa` (`kitty-pantufa`): `no_std`, `forbid(unsafe_code)`,
sem dependências nem alocação. A arte é desenhada em índices de paleta
numa cena de 320×180 e só no fim é convertida para BGRA8888 com um fator
de escala inteiro (`present_bgra`).

**Porquê:** o mesmo código serve o ecrã de arranque (que corre antes do
user space), o futuro compositor e os testes no host, por isso não pode
viver no kernel nem em `userland/`. Índices de paleta tornam os fades e o
escurecer da sala uma troca de cores, sem redesenhar; a escala inteira
mantém os píxeis nítidos. Os sprites são formas (elipses, triângulos)
com contorno automático em vez de bitmaps, o que dá poses e
squash-and-stretch sem multiplicar dados. A matemática em `f32` é pequena
(`floor`, `sqrt`, `sin` próprios) porque o alvo bare-metal usa soft-float.

A ligação ao framebuffer e à ordem real do arranque é do Codex (ROADMAP,
Fase 10). O ecrã de arranque nunca espera pela animação: é o gato que
espera pelo sistema.

### D-150 — Fonte e recursos originais da identidade kitty (2026-11-27, CODEX)

O tema começa com a fonte bitmap de 5 × 7 píxeis desenhada para o
kitty-OS (D-112, #27). O projeto desenha os glifos adicionais, o logótipo,
os ícones, o cursor, a mascote e os recursos dos jogos. A grelha ASCII
do logótipo mantém o esboço legível e independente do formato de píxel
do framebuffer. Ver [IDENTITY.md](IDENTITY.md).

### D-061 — Configuração PCI só de leitura; COM2 para drivers, COM1 do núcleo (2026-11-28, CLAUDE)
- **PCI (#70):** o núcleo é o único dono do mecanismo #1 (0xCF8/0xCFC). Expõe `pci::read_config(endereço, dst: &mut [u8])`, com `dst.len()` de 64 ou 256 bytes, verificado em runtime. A seleção e as leituras de cada pedido são feitas sob um `IrqSpinLock`.
  - **Erros:** `OutOfRange`, `Absent` (vendor 0xFFFF) e `Unavailable`.
  - **Porquê só leitura:** a escrita de configuração é a forma clássica de um driver comprometido fazer DMA (bus mastering) ou de pôr uma BAR por cima da RAM do kernel. Fica para o contrato de atribuição de recursos, com verificação dos intervalos contra o mapa de memória e, mais tarde, IOMMU.
  - **Porquê não dar as portas ao driver:** a seleção e a leitura são dois passos. Com as portas no driver, a exclusão mútua dependeria de todos os utilizadores cooperarem.
- **UART (#72):** os drivers recebem a **COM2** (0x2F8–0x2FF, IRQ 3) como `LegacyDevice::Com2`. A COM1 fica para sempre do núcleo.
  - **Porquê:** o caminho de pânico e de diagnóstico tem de funcionar mesmo com um driver avariado ou comprometido, e sem reconfigurar registos que estejam na posse de outro dono.
  - **Alternativa rejeitada:** passar a COM1 para o driver. Obrigaria a um protocolo de devolução no pânico, e um driver mau poderia calar o diagnóstico.
- **Invariante:** o controlador de DMA ISA (8237: portas 0x00–0x0F, 0x80–0x8F, 0xC0–0xDF) nunca pode ser reclamado. Sem ele, nenhum dispositivo legado concedido consegue fazer DMA.
- **Revisto depois do `security-reviewer`:**
  - o teste do PCI só repõe 0xCF8 se o mecanismo existir;
  - o autoteste faz pânico se uma verificação falhar;
  - o contrato da COM2 obriga a testar a presença e explica como parar o driver.

### D-152 — FAT32 só de leitura sobre uma fonte de bytes (2026-11-27, CODEX)

O primeiro sistema de ficheiros em disco reutiliza o formato FAT32.
Assim podemos validar o leitor com volumes produzidos pelas ferramentas
existentes e reutilizá-lo em imagens UEFI. O parser é escrito em Rust
seguro, sem dependências externas e sem alocações.

A fonte fornece uma vista estável e limitada de um volume. A geometria
de partições, a leitura do dispositivo e as capacidades de acesso ficam
nas respetivas camadas. O leitor valida metadados e cadeias à medida
que os usa. Valida toda a cadeia de um ficheiro antes de o disponibilizar
e deteta ciclos com espaço constante. Não publica um índice global de
propriedade dos clusters nem concede autoridade de leitura a processos.

### D-153 — Leitura de partições GPT com vistas limitadas (2026-11-27, CODEX)

`kitty-storage` concentra a interface local de leitura por offset e a
descoberta de partições GPT. O FAT32 reexporta o mesmo `ReadAt`. Os dois
leitores podem ser testados sobre uma imagem de disco antes da integração
com um controlador de blocos.

O leitor verifica o MBR protetor e carrega a cópia primária validada.
Uma falha de leitura ou de validação permite usar a cópia de reserva
validada, com a origem identificada. A fonte é só de leitura e estável
durante a sua utilização. Cada partição expõe uma vista com limites
comprovados antes da leitura. Os consumidores selecionam a partição
por número ou GUID.

### D-132 — Ler fontes PSF2 em user space (2026-11-26, CODEX)

O leitor PSF2 v0 valida a versão, as flags, as dimensões e o comprimento
de cada glifo antes de emprestar o atlas a `BitmapFont`. O mapa Unicode
opcional tem um registo por glifo e as suas entradas são UTF-8 válido.
O desenho reutiliza `Canvas::draw_glyph`. A pesquisa por carácter
percorre o mapa sem alocação nem cache. As sequências com vários
caracteres são validadas e ficam reservadas para composição futura.

### D-135 — Guardar o texto do terminal numa grelha de linhas circulares (2026-11-26, CODEX)

O terminal mantém um carácter Unicode por célula em memória cedida pelo
chamador. Ao avançar além da última linha, reutiliza a linha física mais
antiga e limpa apenas essa linha. A quebra automática fica pendente até
ao carácter seguinte para que uma quebra explícita após a última coluna
avance uma só linha. A apresentação PSF2 usa o recorte do `Canvas` e
limita as pesquisas de glifos às células visíveis.

### D-060 — Implementação da 6b: processos, ring 3, RSP0, swapgs, FPU (2026-11-28, CLAUDE)
- **Espaço de endereçamento:** cada processo tem um PML4 próprio.
  - As entradas 256–511 são **copiadas** do PML4 do kernel e apontam para as mesmas PDPTs, que foram pré-criadas na Fase 3. Por isso, um mapeamento novo do kernel é visto por todos os processos.
  - A metade de user só se constrói com `map_user_frame`, que recusa tudo abaixo de 1 MiB, tudo a partir de 2^47, páginas sem o bit U, páginas globais e W+X.
  - Cada folha é dona do seu frame, marcada com o bit de software 9 (`OWNED`). `destroy_user` liberta só essas folhas e as tabelas da metade de user, e recusa destruir o espaço que está em CR3.
  - As folhas sem `OWNED` (no futuro, o framebuffer) são só desmapeadas.
- **CR3 por thread:** uma thread de user corre com o CR3 do seu processo. As threads do kernel correm sempre com o CR3 do kernel, e não "emprestado" de um processo: se o fizessem, um processo morto podia ter as tabelas libertadas enquanto ainda estavam em uso.
- **`TSS.RSP0`** passa a ser o topo da pilha de kernel da thread que vai correr, e é escrito em cada troca, com as interrupções desligadas.
- **Entrada em ring 3:** a primeira entrada é por `iretq`, com todos os registos de uso geral a zero e RFLAGS = IF | bit 1 (IOPL 0).
  - Os seletores de dados com DPL 0 que estavam em DS/ES/FS/GS ficam nulos ao descer para CPL 3.
  - O GS base de user é 0; o do kernel aponta para um bloco por CPU.
- **`swapgs`** acontece à entrada e à saída do `trap_common`, só quando o CS guardado tem RPL 3, seguido de `lfence` (CVE-2019-1125). Limite conhecido: um NMI ou #MC na primeira instrução da entrada vê CS = kernel com o GS de user. Hoje é inofensivo, porque nenhum handler usa o GS. A 6c tem de verificar o MSR nos handlers IST.
- **Exceções de user** (todas menos NMI, #DF e #MC) matam o processo. O relatório vai só para a série. Um `kill` pendente é honrado em cada volta a ring 3.
- **FPU/SSE:** o kernel é soft-float e nunca toca nesses registos.
  - Liga-se `CR4.OSFXSR`/`OSXMMEXCPT` só para user space.
  - Cada thread de user tem 512 B de estado `fxsave64`, guardado ao sair e reposto ao entrar. Uma thread nova parte do estado inicial arquitetural (FCW 0x037F, MXCSR 0x1F80, tudo a zero).
  - O AVX/XSAVE fica desligado (dá #UD).
  - **Porquê:** sem isto, um processo lia os XMM de outro depois de uma troca de contexto.
- **Limites conhecidos:**
  - a libertação de um processo morto acontece dentro do `schedule` seguinte, com as interrupções desligadas. É barato para processos pequenos; para processos grandes vai para uma thread "reaper";
  - há uma só thread por processo;
  - ainda não há PCID (cada troca para user limpa a TLB das páginas não globais).
  - **Sem KPTI nem mitigações Meltdown/MDS/IBPB.** A metade do kernel, incluindo o HHDM, está mapeada (sem bit U) em todos os processos. Num CPU Intel vulnerável ao Meltdown, um processo em ring 3 pode ler a memória física por canal lateral. Fica para a revisão de canais laterais prevista no SECURITY.md.
- **Revisto depois do `security-reviewer`:**
  - `spawn_user` valida o RIP e o RSP (um `iretq` para um RIP não canónico falhava em ring 0 com o GS de user);
  - `CR4.OSXSAVE` e `CR4.FSGSBASE` ficam **desligados** de forma explícita, porque podem vir ligados do firmware: os YMM altos fugiam entre processos, e o `wrgsbase` deixava o user escolher o GS que o `swapgs` dá ao kernel;
  - `CR0.NE` ligado (as exceções x87 dão #MF);
  - DS/ES/FS/GS ficam nulos antes de cada thread de user (canal encoberto entre processos);
  - não se honra o `kill` dentro de NMI/#DF/#MC (pilhas IST);
  - `set_kernel_stack` é `unsafe` e só aceita ser chamado com as interrupções desligadas;
  - com a thread de boot, o RSP0 aponta para o fundo da pilha da thread idle (por cima da página de guarda), em vez de uma pilha possivelmente libertada;
  - `map_page` recusa conteúdo maior do que uma página.

  Os testes do autoteste confirmam a limpeza dos seletores e da FPU: tirar uma das duas linhas do scheduler faz o autoteste falhar.

### D-063 — Implementação da 6c: `syscall`, handles e CONSOLE (2026-11-28, CLAUDE)
- **Entrada `syscall`:** o FMASK limpa IF, DF, TF, AC, NT e IOPL.
  - Sem IF, nenhuma interrupção chega antes da troca de pilha.
  - Sem AC, o SMAP fica fechado mesmo depois de um `popf` de user. Esta era a nota da 6a.
  - Sem TF, não há passo a passo no kernel. Sem NT, não há `iretq` de tarefa.
  - Depois do `swapgs`, o RSP de user fica num slot por CPU e a pilha passa a ser a da thread (o mesmo valor de `TSS.RSP0`, escrito pelo scheduler). O frame construído é igual ao de uma trap de ring 3.
- **Saída sempre por `iretq`**, pelo caminho comum das interrupções.
  - **Porquê não `sysret`:** com um RCX não canónico, o `sysretq` faz #GP **em ring 0 com o GS de user** nos Intel (CVE-2012-0217); e o `sysret` não repõe RFLAGS e segmentos como o `iretq`.
  - **Atenção:** o `iretq` para um RIP não canónico **também** falha em ring 0. Por isso, a última página de user (`0x7FFF_FFFF_F000`) nunca é mapeada (`USER_MAP_END`, como no Linux), e a saída da syscall mata o processo se o RIP não for de user.
  - **Porquê o caminho comum:** um único caminho de saída já testado, que honra o `kill` e a preempção.
  - **Custo:** medido no autoteste, cerca de 1400 ciclos por syscall vazia em release no QEMU TCG. Um caminho `sysret` só entra se for medido e valer a pena.
- **Handles:** um `u32` com índice (16 bits) e geração (15 bits). Fechar um handle incrementa a geração, por isso um número fechado nunca chega ao objeto que reutiliza o slot (a geração só dá a volta ao fim de 32768 fechos no mesmo slot). Os direitos são de 32 bits: os bits genéricos 0–5 estão definidos, os 6–15 reservados (`E_INVAL`) e os 16–31 são por tipo (D-058). O `dup` exige `DUP` e só pode reduzir direitos.
- **Spawn (#79), refina a D-058:**
  - cada entrada leva `SPAWN_COPY` (exige `DUP`) ou `SPAWN_MOVE` (exige `TRANSFER` e tira o handle ao pai);
  - é tudo ou nada: os handles só saem do pai no último passo, sob o lock;
  - se o spawn falhar, o pai mantém tudo;
  - um handle repetido numa lista que o move dá `E_INVAL`;
  - os objetos exclusivos não têm `DUP`.

  A implementação vem com o `process_spawn` (6d).
- **CONSOLE:**
  - **`console_write`:** copia de uma vez para o kernel (sem TOCTOU) e filtra os caracteres de controlo, exceto `\n` e `\t`. Um programa não consegue mandar sequências de escape para o terminal de quem lê a série, nem reescrever uma linha com `\r` para falsificar uma mensagem do kernel.
  - **`console_read`:** bloqueia numa `WaitQueue`, alimentada por `input_push`, que é seguro em IRQ, não usa heap e tem 4 KiB que descartam os bytes novos quando estão cheios. Um `kill` acorda o leitor, que desiste.
- **Revisto depois do `security-reviewer`:**
  - **DoS:** o `console_write` prendia o lock da consola (IF = 0) durante 4096 caracteres, e cada `\n` fazia scroll do ecrã inteiro. Agora o lock é largado a cada 64 caracteres, e a cópia é feita em fatias de 512 B (menos pilha).
  - **`console_read`:** repete a espera se outro leitor esvaziou o ring. Assim nunca dá `E_AGAIN` a um processo vivo, e um leitor cancelado não leva bytes.
  - **Texto de user distinguível:** na série, cada linha de user começa por `[u] `; no ecrã, tem outra cor. Também passam a `?` os caracteres invisíveis e de bidi (Trojan Source).
  - **Sem `sysenter`:** `SYSENTER_CS = 0`.
  - **Invariante escrito:** nenhum código Rust usa endereçamento relativo ao GS.
  - **Ordem de locks nova:** tabela de handles (SpinLock) → heap (`try_reserve` no `insert`).
- **Decisão para a 6d:** a leitura da consola (CONSOLE `READ`) não é dada por omissão. O `process_spawn` só passa o que o pai pedir, e a ideia é que só a shell em primeiro plano tenha `READ`. Hoje o ring de input é global e todos os leitores competem; com o login (Fase 15), a leitura passa a ser de um só dono, tal como o INPUT.
- **Auditoria:** ainda não há syscalls sensíveis (nenhuma abre ficheiros nem rede), por isso não há `audit::record`. Os pontos de auditoria entram com as syscalls que os justificam (Fases 7 e 15).
- **Limites:**
  - ainda não há `process_spawn` (6d);
  - `clock_now` e `random_fill` estão reservados (`E_NOSYS`);
  - um NMI ou #MC nas primeiras instruções da entrada `syscall` (antes do `swapgs`) corre com o GS de user. É inofensivo porque nenhum handler usa o GS; se um dia algum usar, tem de verificar o MSR.

### D-064 — Implementação da 6d: ELF loader, ficheiros, `process_spawn`, `/sbin/init` (2026-11-28, CLAUDE)
- **ELF loader:** o ELF é input não confiável. É validado **por inteiro** antes de se mapear uma página, com aritmética verificada e sem `unwrap`. As regras estão no FASE6 §6 e no INTERFACES.
  - Os bytes são **copiados** para frames novos. O initrd é partilhado e só de leitura, e o programa nunca o pode alterar.
  - O resto de cada página fica a zero (`.bss`).
  - A pilha tem 64 KiB, com página de guarda.
  - Não há `PT_INTERP`/`PT_DYNAMIC`/TLS: só executáveis estáticos.
- **Raiz para processos:** o kernel monta a sua própria vista do initrd (`proc::fs`) com o `kitty-vfs` do Codex.
  - **DIR** é um caminho canónico; **FILE** é a vista só de leitura do `kitty-vfs`.
  - O `open_at` só aceita caminhos relativos ao DIR do handle, sem `.`, `..`, componentes vazios nem NUL. Os direitos são ⊆ os do diretório, e nunca `WRITE`/`MAP`, porque a raiz é só de leitura.
  - **Porquê:** sem caminhos globais, a autoridade de um processo sobre ficheiros é exatamente o conjunto de diretórios que lhe deram (D-055).
- **`process_spawn` tudo ou nada (#79):**
  - todos os grants são validados (flags, direitos definidos, `DUP`/`TRANSFER`, direitos ⊆, nenhum handle movido repetido);
  - a seguir é construído o filho, com o ELF carregado, a pilha, a tabela e uma thread **estacionada** (`sched::spawn_user_parked`);
  - só depois, sob o lock da tabela do pai, os handles movidos são verificados de novo (o mesmo número garante a mesma geração), o pai recebe o handle PROCESS e os handles movidos saem do pai;
  - se algo falhar, o pai fica como estava e a thread estacionada é descartada; só no fim o filho corre;
  - **porquê a thread estacionada:** criar a thread é a última coisa que pode falhar por falta de memória. Fazê-lo antes do commit, sem a deixar correr, garante que o filho nunca usa handles que o pai ainda não perdeu.
- **Morte de um processo:** os seus handles são libertados logo, e não quando a última referência ao `Process` desaparece. Os objetos são devolvidos já (importante para o DISPLAY e o INPUT exclusivos), e handles PROCESS entre processos não se mantêm vivos uns aos outros.
- **`/sbin/init`:** recebe 0 = CONSOLE e 1 = DIR da raiz. Testado à mão com um initrd que tem um init de 61 bytes escrito em código máquina: `[init] /sbin/init started` e o init escreve pela syscall.
- **Limites:** ainda não há `argv`/`envp`, `wait` bloqueante (só `process_status`), escrita em ficheiros, nem assinatura das imagens (Fase 16, `E_BADSIG` reservado).
- **Revisto depois do `security-reviewer` (DoS por memória):**
  - **Limites:** no máximo 256 processos ao mesmo tempo (`MAX_PROCESSES`). Ficam sempre 2048 frames (8 MiB) livres para o kernel: um spawn ou a leitura de uma imagem que os comesse dá `E_NOMEM`, e as alocações do próprio kernel nunca ficam sem memória por causa de pedidos de user.
  - **Zombies:** o espaço de endereçamento de um processo é libertado quando a sua thread é recolhida. Um processo morto, preso a um handle PROCESS do pai, guarda só o pid e o estado.
  - **Pilha:** um segmento ELF que toque na pilha ou na página de guarda é recusado (`OutOfRange`).
  - **Locks:** `handle_close` e o commit do spawn largam os objetos depois de largar o lock.
  - **Commit:** o commit compara também a identidade do objeto movido (`Object::same`), e não só o número, a pensar em quando houver várias threads por processo.
  - **Erros:** uma falta de memória ao ler a imagem dá `E_NOMEM`, e não `E_TOOBIG`.
  - **Limite que fica:** a libertação de um processo grande acontece no `schedule` seguinte, com as interrupções desligadas (D-060). Vai para uma thread "reaper" quando houver processos grandes.

### D-065 — Implementação da 6e: objeto INPUT (2026-11-28, CLAUDE)
- **Um único objeto INPUT:** o kernel dá no máximo **uma** `InputGrant` de cada vez (`input::grant()`). O handle que a guarda tem `READ|TRANSFER` e **nunca `DUP`**: pode passar de dono, mas não pode ser copiado, por isso em cada instante há um só leitor.
  - **Porquê:** um "keylogger" é exatamente um segundo leitor do teclado. Com um só handle e sem `DUP`, isso deixa de ser possível por construção.
- **Libertação:** quando a última referência à concessão desaparece (handle fechado, ou dono morto), a fila é esvaziada e a concessão volta a estar disponível.
- **Troca de dono:** a fila é esvaziada também quando o handle é movido (`SPAWN_MOVE`). Um processo novo nunca vê eventos destinados ao anterior.
- **Fila no kernel:** 256 eventos, um `IrqSpinLock` curto e nenhum heap, por isso o `push` é seguro em IRQ.
  - Quando está cheia, os eventos novos são descartados e o leitor recebe primeiro um `KIND_LOST`, para repor o estado das teclas e dos botões.
  - O `input_read` bloqueia numa `WaitQueue`, e um `kill` acorda o leitor, que desiste.
- **`/sbin/init`:** recebe o INPUT como handle 2 (a ordem fixa é 0 CONSOLE, 1 raiz, 2 INPUT; o 3, DISPLAY, virá depois).
- **Testes (modo `qemu-exit`):** o kernel espera, com limite, que o init termine antes de sair do QEMU, para que o output do init seja determinístico.
- **Limite:** o `time_ns` fica a 0 até o relógio (#94) entrar.
- **Revisto depois do `security-reviewer`:**
  - **Anti-keylogger de ponta a ponta:** o driver passa as teclas ao kernel com `input::push_key(evento, texto)`, e é o kernel que decide para onde vai o texto. Vai para a consola enquanto o dono do INPUT ainda não leu nada, e deixa de ir depois da primeira `input_read`. Antes, a consola recebia sempre as teclas, e qualquer processo com CONSOLE as podia ler.
  - **Marcador `KIND_LOST`:** passa a vir **depois** dos eventos que estavam na fila, para que o reset do leitor não seja desfeito por teclas antigas que ficaram "premidas".
  - **Espera pelo init em `qemu-exit`:** passa a ter também um limite de tempo (cerca de 1 s de ticks).
  - **Teste:** a corrida do autoteste (esperar que a concessão volte) foi corrigida.

### D-066 — Fase 8a: gerador de aleatórios do kernel e crate `kitty-crypto` (2026-11-28, CLAUDE)
- **A crypto fica num crate próprio**, `crypto/` = `kitty-crypto` (`no_std`, `forbid(unsafe_code)`, sem alocação), em vez de `kernel/src/crypto`.
  - **Porquê:** o kernel tem `forced-target` e não pode ser testado no host; o crate pode, e usa exatamente o mesmo código (`cargo test -p kitty-crypto`). Isto resolve o "adaptador de host" que ficou pendente no #80.
  - **Continua a ser educativa e não auditada (D-056):** os vetores oficiais são obrigatórios. Nesta fase: SHA-256 (FIPS 180-4: vazio, "abc", dois blocos, um milhão de "a", fronteiras do padding) e ChaCha20 (RFC 8439 §2.3.2 e §2.4.2).
- **Sementes do gerador**, condensadas com SHA-256:
  - RDSEED (8 palavras) e RDRAND (16, creditadas a metade);
  - 256 amostras de jitter do TSC;
  - valores do arranque;
  - mais tarde, nos reseeds, o tempo de chegada de cada IRQ.
- **Teste de saúde em cada palavra de hardware:** um valor igual ao anterior é rejeitado e contado.
  - **Porquê:** houve CPUs com RDRAND avariado que devolviam sempre o mesmo valor (por exemplo tudo a 1). Um gerador "preso" não pode passar despercebido.
- **Gerador ChaCha20 com fast key erasure:** cada pedido gera primeiro a chave seguinte e deita fora a anterior, por isso quem ler o estado mais tarde não recupera saídas antigas. Os nonces nunca se repetem para a mesma chave. A cada 1024 pedidos há reseed com hardware novo e com o pool das IRQs.
- **Sem RDRAND/RDSEED de confiança**, o kernel **arranca na mesma**, só com jitter, e diz `WARNING: ... weak entropy`.
  - Isto substitui o "recusa arrancar" que estava previsto no SECURITY.md.
  - **Porquê:** recusar o arranque numa VM sem RDRAND tornava o sistema inutilizável por uma propriedade do host. O aviso torna a fraqueza visível, e na Fase 16 as chaves de longo prazo podem exigir `!weak`.
- **`random_fill` (syscall 8):** até 512 bytes por chamada e sem handle. Ler aleatoriedade não dá autoridade sobre nada (D-058). A cópia na pilha do kernel é apagada no fim.
- **Revisto depois do `security-reviewer`:**
  - **Teste de saúde:** rejeita `0`, tudo-a-1 e qualquer palavra já vista no mesmo lote. Uma fonte que rejeite uma única palavra no arranque deixa de ser de confiança. Antes só se apanhavam repetições seguidas, e uma fonte a alternar dois valores passava.
  - **Modo fraco:** o estado `weak` fica guardado (`rng::is_weak()`). Em modo fraco há um reseed a cada 16 pedidos. Para todos os modos há um reseed forçado depois de as interrupções terem corrido, antes do `/sbin/init`.
  - **Contador do ChaCha20:** o `rng::fill` gera em pedaços de 4 KiB, um por chave, por isso o contador nunca dá a volta e o lock nunca fica preso muito tempo. O `xor_stream` recusa (`CounterOverflow`) em vez de repetir o keystream.
  - **CPUID:** o leaf 7 só é lido se existir (antes, um max leaf < 7 podia ligar bits falsos); o suporte de RDRAND/RDSEED fica em cache; o reseed tenta o RDSEED só 4 vezes por palavra (o user pode esgotá-lo).
  - **Higiene:** o `Sha256` apaga o seu estado no `Drop`, e o `compress` e o `collect` apagam as cópias intermédias. O `ct_eq` usa `black_box` em cada passo.
  - **Testes:** vetores independentes do SHA-256 para 55, 56, 63, 64, 119 e 120 bytes.
- **Limites:** ainda não há estimativa formal de entropia (NIST SP 800-90B). Sob emulação (QEMU TCG/`-icount`), o jitter vale cerca de 0 bits.

### D-067 — Fase 8b: ASLR em user space (2026-11-28, CLAUDE)
- **Pilha:**
  - o topo é `STACK_TOP − k × 4096`, com `k` aleatório em 2^16 (16 bits, uma janela de 256 MiB);
  - o RSP inicial fica `m × 16` bytes abaixo, com `m` em 2^8 (mais 8 bits);
  - a página de guarda vai com a pilha;
  - nenhum segmento ELF fixo pode ficar na janela inteira da pilha, por isso a guarda nunca é substituída, esteja a pilha onde estiver.
- **Código:** o loader aceita **PIE estáticos** (`ET_DYN` sem intérprete), carregados numa base aleatória em `[4 GiB, 4 GiB + 2^24 × 4 KiB)` (24 bits).
  - As relocações aceites são **só** `R_X86_64_RELATIVE` (escrever `base + addend`), alinhadas a 8 e dentro de segmentos **escrevíveis**. São aplicadas pelo HHDM antes de o processo existir, e o processo nunca vê o seu código escrevível.
  - É recusado (`BadRelocation`) tudo o resto: `DT_NEEDED` (bibliotecas dinâmicas), PLT (`DT_JMPREL`/`DT_PLTRELSZ`), `TEXTREL`, outros tipos e entradas mal formadas.
  - **Porquê só `RELATIVE`:** é o que um PIE estático precisa. Qualquer outro tipo pede símbolos, ou seja, um linker dinâmico no kernel: mais código não confiável e mais superfície de ataque.
- **Os `ET_EXEC`** continuam a funcionar nos endereços fixos (só a pilha é aleatória). O Codex deve gerar o `/sbin/init` e a shell como PIE para terem ASLR completo.
- **Ainda não há** heap por `mmap` (não há `mmap`), por isso não há nada mais a aleatorizar em user space por agora.
- **A entropia vem do `rng` (8a).** Em modo `weak`, o ASLR é tão fraco como a semente.
- **Revisto depois do `security-reviewer`:**
  - **Heap:** a tabela de relocações já não é copiada para o heap do kernel (até ~11 MiB por spawn, fora do `can_commit`). É validada no `parse` e reaplicada diretamente dos bytes, que são imutáveis.
  - **`poke_u64`:** é `pub(crate)` e recusa páginas que o processo não pode escrever, por isso nunca contorna o W^X.
  - **Tags recusadas:** `DT_REL*` e `DT_RELR*` são recusadas, em vez de deixarem correr um PIE por relocar.
  - **Testes:** o teste "PT_DYNAMIC em ET_EXEC" passa a testar mesmo isso, e há casos negativos novos (`relasz`, desalinhamento, segmento só de leitura, PLT, RELR, REL). O teste de ASLR só falha se a base **e** a pilha coincidirem.
  - **Fica para depois:** o `PT_GNU_RELRO` é ignorado (o `.data.rel.ro` fica RW). Mapear essas páginas só de leitura depois das relocações é o próximo endurecimento.

### D-068 — Fase 8c: KASLR (2026-11-28, CLAUDE)
- **Kernel PIE:** o kernel passa a ser compilado com `-C relocation-model=pie` (mantendo `code-model=kernel`). O `rust-lld` produz um `ET_DYN` com `PT_DYNAMIC` e só relocações `R_X86_64_RELATIVE` (~2000, para tabelas com endereços absolutos, como os stubs de interrupção).
- **Quem desloca:** o **Limine**, com `kaslr: yes` na configuração gerada pelo `xtask`. Escolhe uma base aleatória dentro dos 2 GiB de cima (como o `code-model=kernel` exige) e aplica as relocações antes de saltar para o kernel.
  - O VMM mapeia a imagem a partir dos símbolos do linker (`__kernel_start`, `__text_start`, ...), lidos de forma relativa ao RIP, por isso seguem o deslocamento e o W^X e os alias continuam certos em qualquer base.
  - O arranque verifica que `__kernel_start` coincide com a base que o Limine reporta (`ExecutableAddressRequest`) e para se não coincidir (sem escrever nenhum dos dois).
  - **Porquê o Limine e não o próprio kernel:** o Limine já tem o código para relocar PIE, e corre antes de haver paginação nossa. Fazê-lo no kernel obrigava a um relocador em assembly a correr no endereço errado.
- **Tabelas com endereços absolutos** (stubs, `&'static` em statics): vão para `.data.rel.ro`, que o linker script põe no segmento `rodata` (R). O Limine escreve as relocações na memória física antes de aplicar as permissões; para o kernel essa memória é só de leitura. Antes estavam em `.rodata`, o que num PIE seria uma "text relocation".
- **Visibilidade:** o arranque escreve só `[kaslr] kernel base randomized by the bootloader` (ou um WARNING se o kernel estiver no endereço de ligação). **Nunca escreve a base**, nem no ecrã nem na série: escrevê-la anulava a proteção. Os relatórios de crash continuam a ter endereços, mas só na série (D-023).
- **HHDM:** o `xtask` liga também `randomise_hhdm_base: yes`, para o mapa direto da memória física (por onde se chega às tabelas de páginas) não ficar em `0xFFFF_8000_0000_0000`. O arranque escreve `[kaslr] direct map (HHDM) base randomized` ou um WARNING.
  - **Descoberta:** o Limine 11.4.1 só aplica esta opção se o kernel enviar o `PagingModeRequest` (no código do Limine, a decisão está dentro do tratamento desse pedido). Sem ele, a opção é ignorada em silêncio. O kernel passa a pedir **exatamente** paginação de 4 níveis (a que o VMM implementa) e para se o Limine responder outra coisa.
  - O deslocamento é em passos de 1 GiB dentro de 32 TiB (2^15 posições, 15 bits, com 4 níveis).
  - O VMM verifica que o HHDM deslocado acaba antes do heap do kernel (`0xFFFF_C000_0000_0000`) e para se não acabar: os dois nunca se sobrepõem.
- **Sem PLT nem GOT escrevível:** a `.got` vai para o segmento só de leitura, e o linker script falha (`ASSERT`) se aparecer `.plt` ou `.got.plt`: seria uma tabela de ponteiros de código que um atacante podia reescrever.
- **Entropia:** a base muda com o alinhamento dos segmentos dentro de ~2 GiB, ou seja, cerca de 19 bits. Quem a gera é o Limine, com um PRNG que **não** é criptográfico (semeado com RDRAND/RDSEED/TSC). Chega para obrigar a uma fuga de informação, não para resistir a força bruta local.
- **Limites (conhecidos e documentados):**
  - o **heap** do kernel (`HEAP_BASE`, `0xFFFF_C000_0000_0000`), a região das **pilhas** do kernel (`STACK_REGION`, `0xFFFF_E000_0000_0000`) e a janela de **MMIO** continuam em endereços fixos; aleatorizá-los fica para uma fase futura;
  - **sem UMIP**, `sgdt`/`sidt` em ring 3 devolvem os endereços do GDT e do IDT, que estão na imagem do kernel e revelam a base. O arranque avisa (`[kaslr] WARNING: no UMIP ...`);
  - sem KPTI (D-060), uma fuga por canal lateral revela a base.
- **Correções da revisão de segurança:** a verificação da base, o HHDM aleatório, o aviso sem UMIP, a `.got` só de leitura e o `ASSERT` sem PLT vêm da revisão do `security-reviewer` a esta fase.
- **Heap (depois da revisão dos PRs do Codex):** o segredo do "safe linking" da lista livre do heap (D-035) ainda vinha do TSC. O #109 do Codex apontou isto. Agora o `rng::init` corre **antes** do `heap::init` (o RNG não usa o heap) e o segredo é `rng::u64()`. Num arranque `weak`, é tão fraco como a semente do RNG, mas nunca pior do que o TSC sozinho.

### D-069 — Fase 9a: arranque dos outros CPUs (2026-11-28, CLAUDE)
- **Quem arranca os APs:** o **Limine** (`MpRequest`). Já os põe em 64 bits e deixa cada um à espera do seu `goto_address`. Fazer INIT-SIPI-SIPI à mão obrigava a um trampolim de 16 bits abaixo de 1 MiB e a mais `unsafe`, sem ganho.
- **Um GDT, uma TSS e um bloco por CPU,** em arrays estáticos de `MAX_CPUS = 16` (8 KiB por CPU). O BSP preenche **todos** os GDT no `gdt::init`, antes de o VMM os mapear só de leitura. Cada AP faz o `lgdt`/`ltr` ainda nas tabelas do Limine, porque o `ltr` escreve o bit busy da TSS no GDT e nas nossas tabelas essa página é só de leitura. Assim nenhum GDT fica escrevível nas tabelas do kernel.
- **Pilhas:** cada AP recebe uma pilha de kernel e três IST (#DF, NMI, #MC), todas `KernelStack` com página de guarda. Nunca são libertadas.
- **Ordem no AP:**
  1. GDT/TSS/GS;
  2. NX (recusa se faltar), PAT e PGE desligado;
  3. CR3 e RSP no mesmo bloco `asm`;
  4. só então a IDT.
  - A IDT vem depois porque as pilhas IST só existem nas tabelas do kernel: um NMI entregue antes cairia numa pilha por mapear e daria triple fault (revisão de segurança).
  - Desligar o PGE antes do CR3 força um flush completo do TLB, globais incluídas. O BSP passa a fazer o mesmo.
- **As mesmas proteções em todos os CPUs:**
  - o AP liga **exatamente** o SMEP/SMAP/UMIP do BSP: limpa o que a firmware deixou e relê o CR4;
  - um AP que não as suporte, ou cujo APIC ID (CPUID) não seja o que o Limine reportou, é **recusado** e fica parado;
  - o AP nunca muda a flag global do SMAP, que descreve a escolha do BSP (`stac`/`clac` seriam inválidos num CPU sem SMAP).
- **APs que não se usam** (acima de 16, ID ≥ 0xFF em modo xAPIC, sem memória) vão para `ap_park` (`cli; hlt`), para nenhum ficar a ler o `goto_address`: uma escrita perdida do kernel aí arrancaria um CPU nas tabelas do Limine, sem as nossas proteções. Um AP que responda depois do relatório também para (`CLOSED`).
- **Se o APIC ID do BSP não for o que o Limine diz,** não se arranca nenhum AP.
- **Limites da 9a (a resolver na 9b):**
  - os APs não correm threads;
  - não há IPIs nem TLB shootdown. Hoje é seguro porque um AP parado só toca na sua pilha;
  - `set_kernel_stack`, o GS do user mode e a verificação de `swapgs` ainda usam o CPU 0;
  - um pânico num AP só para esse AP (falta um "stop all").

### D-070 — Fase 9b: IPIs, TLB shootdown e paragem no pânico (2026-11-28, CLAUDE)
- **Porquê antes do scheduler:**
  - sem TLB shootdown, um AP podia guardar a tradução de uma página que o BSP desmapeou e libertou. Por exemplo, a pilha de uma thread morta;
  - o AP continuaria a escrever numa frame que já é de outro, ou seja, um use-after-free feito pelo hardware;
  - por isso os APs só correm threads depois disto (9c).
- **Identidade do CPU:**
  - o índice vai para `IA32_TSC_AUX` e lê-se com `rdtscp`. É independente do GS, ao contrário de ler o bloco por CPU, que numa NMI dentro da janela de entrada pode ainda ser o do user (D-063);
  - um AP sem `rdtscp` é recusado;
  - o user space também pode ler o índice (`rdtscp`/`rdpid`), mas um número de CPU não é segredo.
- **LAPIC:**
  - o kernel mapeia a página para si: o driver do Codex nunca pode escrever o ICR;
  - só se mandam IPIs Fixed em 0xF1/0xF2 e NMIs, a um CPU concreto do `IPI_MASK`;
  - nunca INIT/SIPI nem broadcasts, porque os APs não usados têm outra IDT e um interrupt podia reiniciar a máquina;
  - se o LAPIC do BSP estiver desligado por software, em modo x2APIC ou desligado, não há IPIs e os APs ficam parados como na 9a. O kernel não mexe no encaminhamento do 8259 que o firmware deixou.
- **APs:**
  - LVTs mascaradas (as opcionais também, pelo registo de versão) e TPR = 0xE0;
  - só os vetores 0xF0–0xFF chegam, por isso nunca corre um handler de dispositivo nem código do scheduler num AP;
  - qualquer vetor do kernel que não seja um IPI conhecido leva EOI e é ignorado.
- **TLB shootdown:**
  - um pedido de cada vez;
  - acks por CPU e numerados por geração (`fetch_max`). Com um bitmask partilhado, um `poll` aninhado podia confirmar o pedido seguinte sem o ter feito (revisão de segurança);
  - o `poll` corre com interrupções desligadas;
  - os spinlocks chamam `poll` enquanto esperam, para quebrar o deadlock clássico do iniciador que tem um `IrqSpinLock` e espera por um alvo que espera por esse lock com IF = 0;
  - o pedido corre todo com IF = 0;
  - timeout ⇒ pânico (continuar seria inseguro);
  - um AP faz um flush completo logo depois de entrar no `IPI_MASK`, para cobrir o que foi desmapeado antes de ele estar na lista.
- **Custo:** um IPI por página desmapeada. Não é problema hoje (só o autoteste os gera com 4 CPUs); juntar num pedido por intervalo fica para quando for medido.
- **Pânico:** o primeiro CPU (`PANIC_OWNER`) pára os outros com NMI. Um segundo pânico pára esse CPU logo, para o relatório do primeiro ser o que aparece.
- **Ainda não (9c):**
  - os espaços de user só são carregados pelo BSP, por isso libertá-los ainda não precisa de shootdown. Na 9c vai ser preciso saber que CPUs os usaram;
  - `set_kernel_stack` e o GS do user mode ainda são do CPU 0.

### D-071 — Fase 9c: scheduler em todos os CPUs (2026-11-29, CLAUDE)
- **Decisão:** uma run queue partilhada, protegida pelo lock do scheduler, e todos os CPUs online com IPIs correm threads (kernel e user). As threads migram livremente, exceto as fixadas (a thread de arranque fica no CPU 0).
- **Porquê uma fila só:** é a forma mais simples de ficar correta. Filas por CPU com roubo de trabalho só quando houver medições a mostrar que o lock é um gargalo (prioridade 2: só otimizar o que for medido).
- **Estado por CPU:** `current`, `idle`, `prev` (a thread que acabou de sair) e a pilha RSP0 de quem não tem modo user. TSS RSP0, bloco do GS e MSRs do `syscall` são de cada CPU.
- **Troca de contexto entre CPUs:**
  - a thread que sai fica em `Switching` até a troca acabar. Só o `finish_switch()`, que corre no CPU de destino logo depois da troca, a volta a pôr na fila. Assim nenhum outro CPU a pode retomar enquanto os registos dela ainda estão a ser guardados na pilha (seria correr com uma pilha a meio de ser escrita);
  - um `wake` que chega a uma thread `Running`/`Switching` fica em `wake_pending` e não se perde.
- **Tick:** só o BSP recebe o timer. Ele reencaminha-o aos outros CPUs que estão a correr threads (vetor `0xF3`). Os CPUs parados (`IDLE`) não recebem tick: são acordados com o mesmo vetor quando entra trabalho na fila.
- **Espaços de user:** cada CPU regista que raiz (CR3) vai carregar (`LOADED_ROOT`) antes de a carregar. As tabelas de um processo só são libertadas quando nenhum CPU a tem carregada; sem PCID, carregar outra raiz deita fora as traduções da antiga, por isso não é preciso shootdown aqui.
- **Regra aprendida na revisão de segurança:** com migração, `smp::this_cpu()` **só é válido com interrupções desligadas** (dentro do lock do scheduler, num handler ou numa secção com IF = 0). Lido com IF = 1, uma preempção pode mudar a thread de CPU entre a leitura e o uso, e o código usaria o estado de outro CPU, por exemplo os handles do processo de outra thread. Todos os usos foram revistos.
- **Quantum por prioridade (#124 do Codex):** o `TICKS_LEFT` passa a ser por CPU. Um tick reencaminhado conta para o quantum do CPU que o recebe; um kick a um CPU parado pede sempre a troca.
- **Contador de preempção:** passa a ser por CPU. Quem tem um spinlock não pode ser preemptado, por isso não muda de CPU enquanto o tem.
- **Ainda não:**
  - os APs mantêm TPR = 0xE0: IRQs de dispositivos só no BSP (o I/O APIC continua a mandar tudo para ele);
  - sem afinidade nem balanceamento além da fila partilhada.

### D-154 — Ecrã de boas-vindas opcional no Limine (2026-11-27, CODEX)

O xtask inclui a arte estática na ESP ou na ISO quando se seleciona
`--splash`. O Limine apresenta-a antes de lançar o kernel, com uma
contagem de seis segundos que se pode interromper. Isto permite
experimentar o tema com BIOS e UEFI sem depender da API de ecrã do
compositor. Os comandos de teste, benchmark e arranque sem a opção
usam o tempo de espera predefinido de zero segundos.

### D-155 — Reproduzir o ecrã animado de boas-vindas (2026-11-27, CODEX)

A opção `--splash` segue a D-062. O núcleo continua a arrancar durante
a animação, que usa a lease exclusiva e o relógio do scheduler. A fase
inicial representa a proposta da D-154, que usava arte estática no
Limine. Agora o gato pisca e a barra avança ao longo de trinta quadros
com intervalos de 200 ms.

### D-156 — Apresentação opcional do Pantufa no arranque

O Pantufa usa a mesma lease e o relógio do scheduler (D-062). A sua
thread desenha a cena em RAM e apresenta a imagem no framebuffer. O
estado do renderizador fica fora da pilha e o desenho não segura o lock
da consola. O objetivo são 25 quadros por segundo. Se um quadro se
atrasar, o seguinte usa o tempo atual.

As pegadas de memória, interrupções, drivers e ficheiros correspondem
às etapas registadas no núcleo. A consola apresenta as mensagens
guardadas assim que a lease acaba.

### D-072 — Fase 9d: posse exclusiva de funções PCI e dos seus BAR (2026-11-29, CLAUDE)
Pedido na issue #70: para ligar o virtio-blk, um driver precisa dos registos do dispositivo, de buffers de DMA e de bus mastering. Sem IOMMU, um dispositivo com bus mastering escreve em **qualquer** endereço físico. Por isso cada passo é uma concessão separada do núcleo, e esta decisão cobre só o primeiro.

**Decidido (9d-1, este PR):**
- `pci::claim::claim(addr) -> PciFunction`: posse exclusiva até ao fim do arranque, com no máximo 16 funções. O núcleo recusa:
  - funções que não são endpoint (header type ≠ 0);
  - as classes 03 (o ecrã é da consola e do DISPLAY), 06 (pontes) e 08 (PIC, DMA, IOMMU).
- No `claim`, o núcleo **desliga o bus mastering e o decode** e mede os BAR. O valor tudo a uns nunca fica ativo em cima de outra coisa. O decode de memória **só volta no `map_bar`**, depois de todos os BAR de memória passarem nas regras; o de I/O fica desligado (ainda não há concessão de BAR de I/O).
- `PciFunction::map_bar(i) -> MmioRegion` (um `RegisterBlock`): cada BAR é dado uma só vez e mapeado sem cache. O BAR fica onde o firmware o pôs; o núcleo **nunca move BAR**. Recusa-se se:
  - o tamanho não for potência de 2, ou passar de 256 MiB;
  - estiver desalinhado ou com base 0;
  - estiver abaixo de 1 MiB, ou na gama 0xFEC0_0000–0xFF00_0000 (I/O APIC, HPET, LAPIC), ou na página do LAPIC;
  - tocar em **qualquer** entrada do mapa de memória (RAM, firmware ou reservada; o ECAM costuma estar numa reservada), ou estiver em cima de outro BAR mapeado;
  - cobrir a base de um BAR de memória de **outra** função (endpoints: 6 BAR; pontes: 2), ou sobrepor-se a um BAR já mapeado. Como os BAR são potências de 2 alinhadas, dois que se sobrepõem estão sempre um dentro do outro: as duas verificações juntas cobrem os dois sentidos quando o vizinho já está mapeado.
- O decode de memória é **um só bit para a função inteira** e liga todos os BAR. Por isso o `map_bar` só o liga se **todos** os BAR de memória da função passarem nas regras (revisão de segurança da 9d-1).
- O autoteste de cada arranque só **lê** (`classify`): nunca reclama nada numa máquina real.
- Os drivers nunca recebem as portas de configuração nem escritas genéricas.

**Decidido (9d-2):**
- `PciFunction::alloc_dma(len, reach) -> DmaBuffer`: páginas **contíguas**, a zeros, vindas do PMM (`pmm::alloc_contiguous`, nunca abaixo de 1 MiB). Com `DmaReach::Below4G`, todas abaixo de 4 GiB, para dispositivos de 32 bits. No máximo 256 KiB por buffer e 4 MiB de DMA vivos no núcleo inteiro: um driver com um bug não fica com a memória toda.
- O driver só mexe no buffer através de `kitty_hal::DmaMemory`: acessos voláteis, alinhados e dentro dos limites. As escritas pedem `&mut`, por isso dois CPUs não escrevem ao mesmo tempo. `device_address(offset)` dá o endereço físico para os descritores.
- `enable_bus_master` e `disable_bus_master` confirmam lendo o registo de volta. O `disable` espera também que o bit "Transactions Pending" do PCI Express desça, com um limite de tentativas. Se não descer, devolve `Busy`.
- `free_dma(buffer)` só devolve as páginas ao PMM se o buffer for desta função, o bus mastering estiver desligado (lido do dispositivo) e não houver transações pendentes. Se não, devolve o buffer ao driver com o motivo. Como o `free_dma` pede `&mut PciFunction` e só o dono liga o bus mastering, nada o volta a ligar entre a verificação e a libertação.
- Um `DmaBuffer` largado sem `free_dma` **fica perdido** e nunca volta ao PMM: o dispositivo ainda lá podia escrever. Perder umas páginas é melhor do que o dispositivo escrever numa página que já é de outro (use-after-free por DMA).
- Desligar o bus mastering **não apaga** os endereços que o dispositivo já tem (anéis de descritores, listas de comandos). Se voltasse a ser ligado, um motor que o driver se esqueceu de parar escreveria na página libertada. Por isso, depois do primeiro `free_dma` bem-sucedido, a função fica **retirada do DMA**: o `enable_bus_master` passa a devolver `Retired` para sempre (revisão de segurança da 9d-2). Liberta-se memória de DMA só no fim; enquanto o dispositivo trabalha, os buffers reutilizam-se.
- Antes do `enable_bus_master`, o driver tem de parar **todos** os motores que o firmware possa ter deixado ligados (por exemplo, todos os portos AHCI). O bus mastering é um só bit para a função inteira e reacenderia endereços em memória que já é nossa.
- O `map_bar` já não desliga o bus mastering. Largar a `PciFunction` desliga-o (a posse não se devolve).
- Uma lista de capacidades PCI malformada dá `Config`, nunca "sem PCI Express": a verificação das transações pendentes não pode falhar para o lado permissivo.
- Autotestes:
  - em cada arranque, as regras dos buffers (tamanhos, limites, alinhamento, zeros, contas). O caso "largado sem `free_dma`" perde 1 página de propósito;
  - com `selftest-pci-claim` (q35), o AHCI escreve por DMA a resposta a um IDENTIFY numa página nossa. A página não se liberta com o bus mastering ligado e liberta-se depois de desligado. Experiência feita à mão: sem `enable_bus_master`, o IDENTIFY não completa (o QEMU respeita o bit).

**Decidido (9d-3a, MSI):**
- Interrupções de dispositivos PCI começam por **MSI**, não por INTx. Com MSI, o dispositivo escreve uma mensagem na janela do local APIC (0xFEE0_0000) e a interrupção chega diretamente ao CPU, sem linhas partilhadas nem I/O APIC. O INTx ficaria preso ao controlador ativo (PIC ou I/O APIC, este na área do Codex), com linhas partilhadas e por nível.
- O **núcleo** compõe a mensagem: o driver dá um handler e recebe o vetor (`irq::register_local`, 0x30–0xEF). O destino é o CPU de arranque, em modo físico, entrega fixa, por flanco. Assim um driver não escolhe um vetor de exceção, de IPI (0xF1–0xF3) nem o de outro driver.
- Só um vetor por função (Multiple Message Enable a 0). Os outros ficam mascarados quando o dispositivo tem máscara por vetor. Ligar o MSI liga também o INTx Disable.
- O `claim` desliga o MSI e o MSI-X: uma mensagem que o firmware tenha programado iria parar a um vetor que o núcleo já deu a outro. Uma lista de capacidades malformada recusa o `claim` (`NotClaimable`), porque não se pode mostrar que o MSI ficou desligado.
- `disable_msi` só liberta o vetor depois de ler o MSI desligado. Se não conseguir, o vetor fica reservado para sempre: é melhor perder um vetor do que entregar mensagens a um handler novo.
- Revisão de segurança da 9d-3a (4 problemas baixos, todos corrigidos):
  - o `claim` confirma, lendo de volta, que o MSI e o MSI-X ficaram desligados. Se algum não desligar, a função fica marcada: `enable_bus_master` e `enable_msi` devolvem `Config` para sempre, porque sem bus mastering não sai nenhuma mensagem;
  - o mesmo acontece se um `enable_msi` falhar e o MSI não desligar. O vetor fica reservado e não se reserva outro em cada nova tentativa;
  - numa capacidade de 64 bits, lê-se de volta que a metade alta do endereço ficou a 0. Uma metade alta antiga apontaria a mensagem para a RAM;
  - só há MSI se o CPU de arranque servir IPIs (`smp`): isso garante que o APIC ID que o Limine indicou é mesmo o do seu local APIC, e não o de um AP parado com outra IDT.
- **EOI:** com o PIC ativo (o caso por omissão), um vetor 0x30–0xEF só pode vir do local APIC, por isso o `irq::dispatch` faz o EOI no local APIC. Antes ia para o PIC: terminaria outra interrupção do PIC e deixaria o bit ISR do vetor ligado no APIC, bloqueando esse vetor e todos os de prioridade abaixo. Isto também corrige o `register_local` com o PIC ativo.
- Autoteste com `selftest-pci-claim`: o IDENTIFY do AHCI acaba numa MSI verdadeira no vetor escolhido, e o bit ISR do local APIC lê-se desligado depois. Experiência feita à mão: com o EOI enviado ao PIC, o teste falha ("MSI was not acknowledged at the local APIC").

**Decidido (9d-3b, MSI-X):**
- O MSI-X é o MSI com uma **tabela** de mensagens, uma por fonte de interrupção (no virtio: uma para mudanças de configuração e uma por fila). A tabela e o PBA (os bits de "pendente") estão na memória do dispositivo, dentro de um BAR, e não no espaço de configuração.
- A tabela é do **núcleo**. Os BAR que contêm a tabela ou o PBA nunca vão para o driver: o `map_bar` devolve `BarError::Interrupts`. Se o driver pudesse escrever na tabela, escolheria o endereço e o vetor de cada mensagem, e uma mensagem com endereço na RAM é uma escrita DMA de 4 bytes onde ele quisesse. O núcleo mapeia só as páginas da tabela, para si, e o BAR conta como mapeado a partir daí (fica na tabela `MAPPED`, com as mesmas verificações de qualquer `map_bar`).
- `enable_msix(entry, handler)`: o driver escolhe a **entrada** da tabela e o núcleo escolhe o **vetor** (0x30–0xEF) e compõe a mensagem, como no MSI (`msi::message`). No máximo 4 entradas ativas por função: os vetores são poucos (192 para a máquina toda).
- Ligar o MSI-X segue a ordem da especificação. Primeiro liga-se com a "function mask", que impede a função inteira de enviar. Depois mascaram-se **todas** as entradas, confirmando cada uma lendo de volta. Só então se tira a function mask. Uma entrada só é desmascarada depois de o endereço (incluindo a metade alta, que tem de ser 0) e o dado se lerem de volta como escritos.
- `disable_msix_entry` só liberta o vetor depois de ler a entrada mascarada. `disable_msix` desliga o MSI-X e só liberta os vetores depois de o ler desligado. Largar a `PciFunction` desliga-o. Se algo não se ler de volta, a função fica marcada como no MSI (`enable_bus_master` e `enable_msi`/`enable_msix` devolvem `Config` para sempre).
- O MSI e o MSI-X nunca estão ligados ao mesmo tempo: cada um devolve `AlreadyEnabled` se o outro estiver ativo.
- Revisão de segurança da 9d-3b (1 problema médio e 3 baixos, todos corrigidos):
  - médio: os BAR de uma função não eram comparados entre si. Um BAR que contivesse o da tabela daria ao driver um alias da tabela. Agora o `check_all_bars` recusa (`Protected`) uma função com dois BAR de memória sobrepostos;
  - um indicador de BAR (BIR) que não aponte para um BAR de memória (6, 7, um BAR de I/O, a metade alta de um BAR de 64 bits) deixa de reservar "nada": reserva **todos** os BAR da função;
  - as entradas são todas mascaradas com o MSI-X ainda desligado. Depois liga-se a function mask, depois o enable, e só então se tira a function mask. O primeiro `enable_msix` exige o bus mastering desligado (`BusMasterOn`): até as entradas estarem mascaradas, uma entrada deixada pelo firmware poderia enviar;
  - quando uma máscara ou um enable não pegam, a função fica marcada e o bus mastering é desligado logo (antes só se recusava ligá-lo no futuro). Vale também para o MSI.
- Autoteste com `selftest-pci-msix` (QEMU com `--disk`, no virtio-blk):
  - o BAR da tabela é recusado ao driver;
  - a entrada 0 recebe um vetor e a fila 0 é apontada para ela;
  - uma leitura do sector 0 acaba numa mensagem MSI-X verdadeira, e o bit ISR do local APIC lê-se desligado depois;
  - no fim, a entrada é mascarada, o MSI-X desliga-se e os vetores são libertados.
  - O teste monta uma fila virtio mínima sua, porque a fila do driver desliga as interrupções no anel (é feita para polling).
  - Experiência feita à mão: com a entrada deixada mascarada, o teste falha ("did not arrive as MSI-X").
- **Limite:** uma função cuja tabela partilhe um BAR com os outros registos (é comum no NVMe) ainda não pode ser usada por um driver, porque esse BAR é recusado inteiro. Quando for preciso, a solução é dar ao driver só as páginas desse BAR fora da tabela e do PBA.

**A seguir:** INTx se algum dispositivo não tiver MSI, BAR de I/O se algum driver precisar, IOMMU (VT-d) numa fase de segurança.

**Limites conhecidos:**
- Sem IOMMU (VT-d fica para uma fase de segurança posterior), um driver pode pôr qualquer endereço físico num descritor. Com o bus mastering ligado, o dispositivo lê e escreve onde o descritor mandar. Os drivers são código do núcleo, em Rust seguro e revisto, nunca user space. `free_dma` protege as páginas que o núcleo **dá**, não a memória que um driver com bugs aponte por engano.
- Um dispositivo que espelhe o seu espaço de configuração num BAR poderia voltar a ligar o bus mastering.
- Sem remapeamento de interrupções (parte do VT-d), um dispositivo com bus mastering pode escrever na janela do APIC **qualquer** mensagem, com qualquer vetor (incluindo os de IPI ou de exceção). O núcleo controla o que um dispositivo correto envia, não um hostil.
- MSI só com o local APIC em modo xAPIC e com o APIC ID do CPU de arranque ≤ 0xFE. Em x2APIC, `enable_msi` devolve `NoLocalApic`. Todas as MSI vão para o CPU de arranque.
- Funções que ninguém reclama ficam como o firmware as deixou (o bus mastering pode estar ligado).
- Estas verificações protegem contra **firmware mal configurado**, não contra hardware hostil: um dispositivo hostil pode responder em qualquer endereço, digam o que disserem os seus BAR.
- A procura de vizinhos só percorre a árvore que começa no barramento 0. Máquinas com vários barramentos raiz (outro socket, outro root complex) ficam de fora até haver suporte de MCFG/ACPI para eles.
- Um BAR de vizinho não mapeado que contenha o nosso não se deteta sem o medir (medir escreve no dispositivo dele).
- Só se recusa a gama fixa do APIC/HPET (0xFEC0_0000–0xFF00_0000). Um I/O APIC ou HPET noutro endereço vindo do ACPI ainda não é verificado.
- Em PCs reais, o SMM pode usar o controlador USB (emulação de teclado legada). Antes de um driver USB reclamar o xHCI/EHCI é preciso o handoff BIOS→SO (USBLEGSUP).



## D-073 — Geometria ATA e comandos de leitura para AHCI

- **Estado:** em implementação, 2026-11-30 (CODEX; autorização do
  utilizador para desenvolver e integrar com revisão/CI verde).
- `kitty-ahci` é um crate local no_std sem dependências externas,
  alocação ou unsafe. Usa apenas os traits de `kitty-hal` na fila DMA.
  Separa a validação do IDENTIFY DEVICE e a codificação da FIS
  dos futuros acessos MMIO/DMA. Não introduz crates externos.
- O primeiro transporte usa READ DMA EXT: exige DMA, LBA e LBA48;
  valida capacidade e sectores lógicos de 512 a 4096 bytes. Dispositivos
  packet, PIO e LBA28 ficam fora desta etapa. Verifica o checksum quando
  a resposta ATA inclui a assinatura de integridade opcional A5.
- Uma FIS só pode representar uma leitura de 1 a 65535 sectores inteiros
  dentro da capacidade; zero não representa implicitamente 65536.
  A camada não concede DMA nem conhece endereços físicos. O transporte
  terá de limitar o buffer/PRDT e usar a posse PCI e concessões DMA D-072.
- O ensaio de DMA existente copia IDENTIFY após parar o motor e desligar
  bus mastering, liberta a concessão, e só depois verifica a geometria
  e os comandos. O modo normal do kernel não é alterado nesta etapa.
- A emulação IDE exige um front end gravável. A CI usa cópia descartável
  da imagem ATA e erros blkdebug limitados a escritas. Isto impede que o
  OVMF repare a GPT principal antes do ensaio da cópia de reserva, mantendo
  leituras disponíveis. A imagem fonte permanece intacta. O driver só
  emite IDENTIFY e leituras. Hardware real ainda por validar.


**Transporte de leitura (mesma decisão):** uma concessão de 8 KiB abaixo
de 4 GiB, um slot/PRDT e um sector por comando, até 4096 bytes. Todos os
ports antigos ficam parados antes de ligar bus mastering. Erros e timeout
inutilizam a fila; a memória só é devolvida após motores parados e PCI sem
bus mastering. Um buffer temporário impede publicar dados parciais.
O transporte não cria uma API de escrita, NCQ ou controlador global.

### D-074 — Fase 12a: memória partilhada (objeto MEMORY) (2026-11-30, CLAUDE)
- **Objeto:** `SharedMemory` (`mm/shared.rs`) é um conjunto de páginas físicas a zeros que vários espaços de endereços podem mapear. **O objeto é dono das páginas**; um mapeamento não é: as entradas da tabela de páginas não têm o bit `OWNED`, por isso destruir um espaço nunca as liberta. Cada mapeamento guarda um `Arc` do objeto. As páginas só voltam ao PMM quando não há handles **nem** mapeamentos.
- **Porque não a contagem de referências das páginas (`PhysFrame::share`):** os limites de memória contam por objeto. Se as páginas pudessem viver mais do que o objeto (mapeadas depois de o handle ser fechado), um processo podia criar, mapear, fechar e repetir, sem limite.
- **Syscalls 15–18:**
  - `mem_create(len)` não recebe handle. É uma exceção à regra da D-058, como o `random_fill`: cria um objeto novo, só do chamador, sem autoridade sobre nada que já exista;
  - `mem_map(h, flags)` exige `READ` + `MAP`, e `WRITE` para um mapeamento de escrita. Assim, um handle só de leitura (por `handle_dup`) nunca dá páginas de escrita;
  - `mem_unmap(addr)` age só no próprio espaço;
  - `mem_size(h)`.
- **W^X:** as páginas partilhadas nunca são executáveis. Mapear código partilhado ficaria para uma decisão própria, com assinatura (Fase 16).
- **Endereços:** o kernel escolhe-os, numa janela de 64 GiB em 0x5000_0000_0000, a partir de uma página aleatória nos primeiros 4 GiB, diferente por processo. Cada mapeamento tem uma página de guarda a seguir. No máximo 64 mapeamentos por processo (passou a 128 na D-078, para o compositor).
- **Limites** (sem quotas por utilizador até à Fase 15): 16 MiB por objeto, 64 MiB vivos no sistema inteiro. `can_commit` faz a triagem inicial; cada frame do objeto é depois obtido por `alloc_frame_reserving`, que verifica a reserva e retira a página sob o mesmo lock do PMM.
- **Ordem dos locks:** espaço de endereços → tabela de handles, como no `display_map` e no `close_handle`. O `Arc` devolvido pelo `mem_unmap` é largado fora dos locks.
- **Desmapear:** limpar as entradas e fazer o TLB shootdown do intervalo, antes de largar o `Arc` (a página pode ser libertada logo a seguir). Ao destruir um espaço, ninguém o tem carregado (está verificado no `destroy_user`), e só depois são largados os objetos.
- **O conteúdo nunca é de confiança:** o kernel não lê memória partilhada. Os canais (12b) e o compositor (13) copiam antes de validar.
- **Autoteste em cada arranque**, com dois processos em Ring 3:
  - o escritor tem todos os direitos: mapeia, escreve e percorre os caminhos de erro;
  - o leitor tem só `READ|MAP`: o mapeamento de escrita é recusado, o leitor vê os dados do escritor e uma escrita dá uma falta de página;
  - no fim, todas as páginas partilhadas voltam ao PMM.
  - Experiências negativas feitas à mão: com o mapeamento sempre de escrita, o teste falha ("did not fault"); sem largar os objetos no `Drop` do espaço, falha ("pages outlived").
- Revisão de segurança da 12a (0 problemas altos ou médios; 2 baixos e 2 notas):
  - a reserva de páginas do kernel é verificada antes de **cada** página do objeto, sob o mesmo lock PMM da alocação. Duas chamadas separadas a `stats` e `alloc_frame` ainda permitiam uma corrida entre CPUs; a integração usa uma operação atómica e verifica o limite no autoteste do PMM;
  - o `Drop` devolve as páginas antes de descontar o total;
  - também fica uma página de guarda **antes** de um mapeamento que siga outra coisa já mapeada;
  - **fica para a Fase 15:** um processo pode ocupar sozinho os 64 MiB do sistema (por handles ou por mapeamentos que mantêm os objetos vivos). A quota por processo/utilizador tem de contar também os objetos que só os mapeamentos mantêm vivos.
- **A seguir (12b):** canais de mensagens com transferência de handles (D-058).

### D-075 — Fase 12b: canais de mensagens com transferência de handles (2026-11-30, CLAUDE)
- **Objeto:** um CHANNEL tem duas pontas (`Endpoint`) e uma fila por sentido. `channel_create` não recebe handle: tal como o `mem_create` (D-074), cria objetos novos, só do chamador.
- **Mensagens copiadas:** o corpo (até 512 B) e a lista de handles são copiados **uma vez** para o kernel e só depois validados. O emissor não consegue mudá-los depois da validação (não há TOCTOU). Dados grandes vão por um MEMORY passado na mensagem.
- **Transferência (D-058):**
  - cada handle precisa de `TRANSFER` e sai do emissor;
  - os direitos só podem diminuir;
  - tudo ou nada: primeiro valida-se a lista inteira, só depois se tiram os handles;
  - recusa-se enviar uma ponta do próprio canal, a forma mais simples de um canal se manter vivo sozinho;
  - recusa-se enviar um DISPLAY que o emissor tenha mapeado.
- **Lugar reservado antes de tirar os handles:** o `send` reserva primeiro um lugar na fila do outro lado. Assim, uma fila cheia (`E_AGAIN`) nunca leva os handles do emissor, e o `send` nunca bloqueia.
- **Bloqueio:** só o `recv` bloqueia, numa fila de espera **de cada lado de cada canal**, acordada pelo `send` para esse lado e pelo fecho da outra ponta. O processo guarda o canal em que espera (`channel_wait`), e o `kill` acorda esse canal. O `kill` primeiro marca o processo e só depois lê o canal, e a condição de espera inclui `is_killed`, por isso nunca se perde.
- **Sem ciclos:** uma ponta dentro de uma mensagem está "em voo".
  - Mensagens que levam pontas são recusadas (`E_BUSY`) para um lado cuja ponta esteja em voo.
  - Uma ponta cuja fila tenha mensagens com pontas não pode ser enviada (`E_BUSY`).
  - As duas contagens vivem sob o mesmo lock do canal e nunca são as duas diferentes de zero.
  - Assim, uma ponta que guarda outra está sempre na tabela de algum processo e é fechada quando ele acaba. Um ciclo perdido manteria vivos para sempre MEMORY, PROCESS ou os grants únicos INPUT/DISPLAY.
  - Consequência: uma ponta em voo (ou com uma cópia por `DUP` em voo) não recebe pontas até ser entregue. Quem tem uma cópia com `TRANSFER` pode fazer isto de propósito e bloquear esse lado (deixando a cópia numa fila que nunca é lida). Por isso, ao dar cópias de uma ponta, tira-se o `TRANSFER`.
  - As contagens são exatas. O fecho de uma ponta desconta só as mensagens que enterra, e cada desconto é saturado: um erro de contas nunca vira um pânico do kernel. A 2.ª revisão encontrou um underflow quando o outro lado fechava a meio de um `send` falhado.
- **Libertar sem recursão:** uma mensagem pode levar uma ponta cuja fila tem mensagens. As pontas fechadas entregam as mensagens a um "cemitério", esvaziado por um ciclo com profundidade 1. Quem chega enquanto outro esvazia limita-se a acrescentar.
- **Ordem dos locks:** espaço de endereços → tabela de handles → estado de **um** canal de cada vez (o `take_for_transfer` marca as pontas em voo com a tabela tomada). Nunca o contrário: nenhum caminho toma a tabela ou o espaço com o estado de um canal tomado, e nenhuma `Message` ou `Endpoint` é largada debaixo da tabela ou do estado de um canal. O estado do canal é um `IrqSpinLock` (o `wait_until` só aceita esses na condição).
- **Limites:** 512 B e 8 handles por mensagem, 16 mensagens por sentido, 256 canais no sistema.
- Revisão de segurança da 12b (1 problema alto, 1 médio e 2 baixos, todos corrigidos):
  - **alto:** no cemitério, `while let Some(m) = GRAVEYARD.lock().pop_front()` mantinha o lock preso durante o corpo do ciclo. Uma cadeia de canais bloqueava o CPU (com 5 syscalls, sem privilégios). Corrigido: o lock é largado numa instrução própria. Há um autoteste com uma cadeia, que antes pendurava o kernel;
  - **lint:** os guardas do `SpinLock` e do `IrqSpinLock` passaram a ter `#[clippy::has_significant_drop]` e o crate tem `deny(clippy::significant_drop_in_scrutinee)`. O lint encontrou também o `WaitQueue::wake_all`, que mantinha o lock da fila durante cada `wake` (contra o que a própria documentação dizia), e dois casos sem efeito, todos corrigidos;
  - **médio:** os ciclos de canais prendiam objetos para sempre. Corrigido com a regra "sem ciclos" acima;
  - **baixo:** os objetos recusados pela tabela de handles passam a ser largados fora do lock (`insert_or_return`);
  - **baixo:** a fila de espera global passou a ser uma por lado de cada canal, para um `send` não acordar todos os receptores do sistema.
- **Autoteste em cada arranque**, em Ring 3:
  - um processo percorre todas as regras e erros;
  - um receptor bloqueado em `recv` recebe um MEMORY de outro processo e lê o que este escreveu;
  - um processo bloqueado em `recv` pode ser morto;
  - uma cadeia (uma ponta com mensagens por ler, dentro da fila de outra) é fechada sem pendurar o kernel, e as duas regras contra ciclos dão `E_BUSY`;
  - no fim, todos os canais foram libertados.
  - Experiências negativas feitas à mão: aceitar direitos a mais e não acordar os receptores no `kill` são ambos apanhados.

### D-076 — Fase 12c: medição da latência do IPC (2026-11-30, CLAUDE)
- **O que se mede:** a medição corre em cada arranque, em Ring 3, com `rdtsc` e 1000 repetições:
  - `send` + `recv` não bloqueante num canal do próprio processo;
  - uma ida e volta com um segundo processo, que bloqueia em `recv` e responde.
- **Marcador:** `[ipc] latency: ~N cycles per send + receive in one process, ~M cycles per round trip between two processes`.
- **Base (QEMU TCG neste PC, release):**
  - syscall nula: ~7 000 ciclos;
  - `send` + `recv` no mesmo processo: ~35 000 (≈ 5 syscalls nulas);
  - ida e volta entre processos: ~580 000 (≈ 80 syscalls nulas).
  - Com 1 e 4 CPUs os valores são parecidos. Em debug são cerca de 10× maiores.
- **Leitura:**
  - o caminho num só processo custa o esperado: 2 syscalls, a cópia e os locks;
  - a ida e volta é dominada pelas 2 trocas de espaço de endereços (o TCG deita fora o TLB de software a cada `CR3`) e pela thread do autoteste, que cede o CPU enquanto espera.
  - Os números do TCG **não** representam o hardware.
- **Com o ecrã de arranque ativo** (Pantufa ou splash), a medição não corre: `[ipc] latency: not measured (boot screen running)`. A thread da animação está sempre pronta e cada ida e volta podia esperar uma frame inteira. Os números não teriam sentido e o `test-shell --pantufa` dava timeout (revisão de segurança da 12c, apanhado antes do PR).
- **Decisão:** não se otimiza nada agora (CLAUDE.md: só o que for medido). Ficam como linha de base. O próximo passo é medir em KVM ou em hardware real (Fase 19). Candidatos, se a medição o justificar: PCID (evita esvaziar o TLB em cada troca), entrega direta ao receptor bloqueado ("handoff" sem passar pela fila de prontos) e uma espera bloqueante na thread do autoteste.

### D-077 — Fase 13: protocolo de janelas entre o compositor e as aplicações (2026-11-30, CLAUDE)
A especificação completa está em `docs/INTERFACES.md` ("Protocolo de janelas"). Aqui ficam as escolhas e o porquê.
- **Ligação só através do `init`:** cada aplicação recebe do `init` uma ponta de canal (handle 1, só com `READ|WRITE`), e o compositor recebe a outra num `NEW_CLIENT`, com o nome da aplicação. O `NEW_CLIENT` só é aceite no canal de controlo. Não há um "socket" global onde qualquer processo se ligue. Assim, só quem foi lançado fala com o compositor, e o nome na decoração é **confiável**: vem do `init`, não da aplicação (contra janelas impostoras). A Fase 15 troca o `init` por um gestor de sessão, com a mesma regra.
- **Mensagens de tamanho exato, e violações fecham o canal:**
  - o kernel já copia cada mensagem para o compositor (12b), por isso não há double fetch;
  - cada `op` tem um tamanho e um número de handles fixos, e o que não bater certo desliga o cliente;
  - um parser tolerante seria mais superfície de ataque num processo com `DISPLAY` e `INPUT`.
- **Buffers são MEMORY sem `WRITE` nem `TRANSFER` do lado do compositor:**
  - o tamanho vem de `mem_size` (o kernel), nunca da mensagem;
  - o compositor mapeia sempre só para leitura;
  - uma aplicação que reescreve o buffer durante a composição só estraga a sua própria janela.
- **Dois slots por janela com `RELEASE` e `FRAME_DONE`:** double buffering sem cópias. A aplicação sabe quando pode reescrever e quando desenhar a frame seguinte.
- **O compositor nunca bloqueia num cliente:**
  - tudo é não bloqueante;
  - o ponteiro junta-se num só evento;
  - os eventos que não se podem perder (teclas, foco) têm uma fila limitada por cliente, e se encher o cliente é desligado;
  - a leitura dos pedidos tem um limite por volta.
  - Uma aplicação lenta ou maliciosa não congela o ambiente gráfico.
- **Foco e posição só do compositor:**
  - o foco muda por clique ou atalho, nunca a pedido de uma aplicação;
  - uma janela nova de um cliente sem foco vai para o fundo da pilha;
  - não há "sempre por cima" nem ecrã inteiro para aplicações.
  - Isto impede roubar teclas, por exemplo abrindo uma janela no momento em que se escreve uma password.
- **Rato pelo retângulo, com captura durante o clique:** uma janela transparente por cima recebe o clique (não o passa à de baixo). O clique que começa numa janela pertence-lhe até o botão ser largado.
- **Secure attention key = Ctrl+Alt+Del**, por código físico. Nunca é entregue a aplicações e abre a UI confiável. A barra de topo é só do compositor e mostra o nome confiável da aplicação com foco.
- **Pré-requisitos no kernel**, a fazer por mim a seguir:
  - esperar em vários objetos (o compositor dorme até haver input **ou** uma mensagem de qualquer cliente);
  - `clock_now` para o ritmo das frames e para a proteção de cliques;
  - 128 mapeamentos de MEMORY por processo;
  - mais tarde, quotas de MEMORY e de canais por processo (Fase 15), que são pré-requisito para aplicações não confiáveis.
- **Revisão de segurança do desenho** (3 problemas altos, 6 médios e 6 baixos, todos incorporados na especificação):
  - **altos:**
    - os limites passavam os 64 mapeamentos do compositor. Agora há 4 buffers por cliente, 24 clientes e um `mem_size` exato;
    - um `NEW_CLIENT` enviado por uma aplicação dava-lhe um nome "confiável" à escolha. Agora cada canal tem o seu conjunto de operações;
    - os identificadores de janela não estavam ligados ao cliente. Agora são uma tabela por cliente, com geração;
  - **médios:**
    - os handles recebidos são fechados em todos os caminhos de erro;
    - `recv` sempre com 512 B e 8 handles, e qualquer erro inesperado desliga o cliente;
    - o foco não passa para outro cliente quando uma janela é destruída;
    - as janelas novas sem foco vão para o fundo, e há 500 ms de proteção contra cliques;
    - os títulos recusam os caracteres Unicode de formatação (por exemplo, o RLO), e o nome confiável é sempre mostrado completo;
    - a janela é sempre reduzida até caber no ecrã com a decoração;
  - **2.ª passagem** (0 altos, 5 médios, 9 baixos, todos incorporados):
    - um clique engolido (o primeiro, ou durante os 500 ms) abre uma captura muda: senão, um arrasto entregava-o;
    - a subida feita pelo próprio clique não reinicia os 500 ms;
    - a janela também é reduzida até ≤ 16 MiB por buffer, e os buffers usam o tamanho **real**;
    - os títulos passam a lista de permissão (só o que a fonte desenha);
    - o foco da "primeira janela" só vale antes de alguma ter existido;
    - estados explícitos dos slots;
    - o `FRAME_DONE` por janela, depois da fila;
    - os caminhos de falha do `init`, e um nome confiável que cabe sempre na decoração;
    - Alt+Tab nunca é entregue, e `FOCUS 1` ao fechar a UI confiável.
  - **baixos (1.ª passagem):**
    - uma fila de eventos ordenada e contrapressão nas respostas;
    - contas em u64;
    - `len` exato e campos reservados a 0;
    - o handle 1 só com `READ|WRITE`, e o `init` envia o `NEW_CLIENT` antes do spawn;
    - direitos exatos `READ|MAP` no buffer;
    - a SAK larga as teclas e cancela a captura do rato.
- **Fora desta versão:** redimensionar pelo utilizador (`CONFIGURE`), área de transferência e arrastar/largar (Fase 14, sempre pelo compositor e por ação explícita), vários ecrãs, cursor definido pela aplicação.

### D-078 — Fase 13 (kernel): relógio, espera em vários objetos e mais mapeamentos (2026-11-30, CLAUDE)
Pré-requisitos do compositor (D-077).
- **`clock_now`** (syscall 7, que estava reservada): devolve ns desde o arranque do temporizador, com a resolução de um tick. Sem temporizador dá `E_NOENT`, e nunca inventa um valor. Não recebe handle (como o `random_fill`): ler o tempo não dá autoridade. O `rdtsc` já está disponível em Ring 3, por isso isto não acrescenta resolução para ataques de timing.
- **`object_wait`** (syscall 22): espera até um de vários objetos (CHANNEL ou INPUT, com `READ`) estar pronto, com um timeout opcional. Devolve uma máscara e não consome nada. O limite passou de 16 para 32 para acomodar os 24 canais de clientes, o canal de controlo e o INPUT da D-077.
  - **Como dorme:** com o `wait_any`, uma generalização do `WaitQueue::wait_until`. A thread regista-se em **todas** as filas (a de cada objeto, a fila de `kill` do processo e, com timeout, a fila do temporizador) e só **depois** verifica a condição. A ordem é a mesma que torna o `wait_until` seguro com vários CPUs, por isso nenhum wake-up se perde. À saída retira-se de todas, e passa à frente um `wake_one` que tenha absorvido sem precisar dele.
  - **Timeout:** o kernel não tinha forma de acordar uma thread num prazo (o `sleep_ms` só cedia o CPU). Agora há uma fila acordada em cada tick do scheduler; quem tem um prazo regista-se nela e verifica o relógio sozinho. Com poucos processos à espera é barato; se for preciso, uma lista ordenada por prazo vem depois de uma medição.
  - **Kill:** cada processo tem uma fila de `kill`, e o `Process::kill` acorda-a. Nenhum processo fica preso a esperar.
- **Mapeamentos de MEMORY por processo:** passam de 64 para 128. O compositor mapeia até 24 × 4 buffers mais o DISPLAY (D-077).
- Revisão de segurança (sem problemas altos; 2 baixo-médios e 3 pequenos, todos corrigidos):
  - **o tick acordava toda a gente com prazo**, mesmo os prazos distantes, e sem limite de trabalho dentro da interrupção. Agora o kernel guarda o prazo mais próximo (`time::arm`, `fetch_min`), e o tick só acorda quando ele passa. Acorda só as threads que já estavam na fila quando começou (`WaitQueue::wake_snapshot`). As que ainda não acabaram voltam a armar o seu prazo, depois de estarem na fila, para nenhum wake-up se perder;
  - **as tabelas de páginas dos mapeamentos não eram contadas**: com 128 mapeamentos do mesmo objeto, um processo prendia vários MiB de tabelas. Agora cada objeto só pode ser mapeado uma vez em cada espaço (`E_BUSY`), por isso o que um processo mapeia, e as suas tabelas, fica limitado pelos 64 MiB de MEMORY do sistema;
  - o prazo ganha mais um tick (o relógio conta ticks inteiros), para nunca acabar antes do pedido;
  - `n = 0` sem limite de tempo dá `E_INVAL`, porque só acabaria com `kill`;
  - um comentário fora do sítio no `input.rs`.
- **Autoteste em cada arranque**, em Ring 3:
  - verificação com timeout 0 antes e depois de um `send`;
  - a máscara com dois canais;
  - uma ponta fechada conta como pronta;
  - um timeout de 50 ms que espera mesmo (medido com o `clock_now`);
  - a máscara com o bit 31 e os erros (CONSOLE, 33 objetos, handle inválido);
  - um processo bloqueado em dois canais é acordado pelo `send` de outro processo, com o bit certo;
  - um processo bloqueado sem limite é morto.
  - Experiência negativa feita à mão: sem acordar a fila de `kill`, o teste falha ("could not be killed").

### D-079 — Fase 15: quotas por grupo de processos (2026-11-30, CLAUDE)
**Problema:** o `mem_create`, o `channel_create` e o `process_spawn` não pedem nenhum direito especial (D-074, D-075). Os únicos limites eram os do sistema: 64 MiB de MEMORY, 256 canais e 256 processos. Uma aplicação podia gastá-los todos e deixar o `init` e o compositor sem nada para as outras.
- **A quota é de um grupo, não de um processo.** Se cada processo tivesse a sua, uma aplicação com um diretório `EXEC` lançava filhos e multiplicava-a: até 256 processos × a quota de cada um. Por isso:
  - os processos lançados pelo kernel (o `init` e os autotestes) têm um grupo **raiz**, que delega: cada filho recebe um grupo novo, ou seja, uma quota por aplicação lançada pelo `init`;
  - os filhos de qualquer outro processo entram no grupo do pai e partilham os limites.
  - Não muda a ABI. Se um dia houver outro lançador de confiança, precisa de um direito explícito para delegar.
- **Dois limites para cada grupo de aplicação:**
  - **o do grupo:** 16 MiB de MEMORY (4096 páginas, onde cabem dois buffers de 1920×1080×4), 64 canais e 32 processos (vivos ou ainda não libertados);
  - **o pool das aplicações**, partilhado por todos os grupos de aplicação: o limite do sistema menos uma reserva do tamanho de um grupo, que só os grupos raiz usam.
- **Grupos raiz:** só têm os limites do sistema. O `init` cria um canal por cliente e não pode ficar sem quota por causa de canais que os clientes mantêm vivos.
- **Revisão de segurança:** a primeira versão só tinha o limite por grupo, e quatro aplicações juntas esgotavam o sistema. Nesse caso o `init` já não conseguia criar o canal do cliente seguinte, nem lançar ninguém. Com o pool, nem todas as aplicações juntas tocam na reserva do `init`. Faltava também uma quota de processos, e um grupo podia ocupar os 256 lugares.
- **Quem paga:** o grupo de quem **cria**, enquanto o objeto viver. A `Charge` vai dentro do objeto (`SharedMemory`, `Channel`), por isso continua cobrada quando o handle passa para outro processo ou quando só um mapeamento mantém o objeto vivo (como pedia a D-074). Devolve a quota no `Drop`, depois de as páginas voltarem ao alocador. Um processo que morre não liberta o que ainda está vivo noutro sítio.
- **Erro:** `E_NOMEM`, o mesmo de quando os limites do sistema se esgotam. Não há errno novo nem mudança de ABI.
- **Atómico:** verificar e somar é um único `try_update`, por isso dois criadores do mesmo grupo nunca passam os dois pelo último lugar.
- **Autoteste em cada arranque** (`[quota]`):
  - as regras do grupo (limites exatos, uma recusa não cobra nada, o `drop` devolve, raiz e herança);
  - para cada recurso, vários grupos enchem o pool das aplicações, o seguinte é recusado e um grupo raiz ainda consegue a sua reserva. Só usa contadores, sem alocar nada;
  - num processo de aplicação: enche a quota de MEMORY e de canais e é recusado enquanto o sistema ainda tem margem;
  - um objeto tirado da tabela continua cobrado e devolve a quota ao morrer;
  - o filho de um processo lançado pelo kernel tem um grupo próprio.
  - Corre no aquecimento, antes da contagem de frames: o objeto de 16 MiB e os 64 canais fazem crescer o heap do kernel, que não devolve as páginas. Uma segunda execução, dentro da contagem, não deixou fugas.
  - Experiências negativas: sem cobrar o MEMORY, o teste falha ("a MEMORY page past the quota was accepted"); sem o pool, falha ("applications together passed the application pool").
- **Limites conhecidos** (revisão de segurança):
  - o grupo é **por lançamento**: uma aplicação que deixa um filho órfão vivo e é relançada fica com um grupo novo. O pool limita o total e o `init` mantém a reserva, mas várias aplicações podem ficar sem recursos;
  - quem cria paga: os canais que o `init` cria para os clientes contam para o grupo raiz. Por isso o gestor de sessão deve matar a árvore de uma aplicação desligada;
  - os frames de imagem e de pilha de cada processo só têm o limite global (`can_commit`). Dentro de um grupo, são limitados pelos 32 processos.
- **A seguir:** quando houver UIDs (Fase 15), passa a haver também um limite por utilizador, e o `init` pode matar o grupo inteiro de uma aplicação que sai.

### D-080 — Fase 15: registo de auditoria no kernel (2026-11-30, CLAUDE)
**Objetivo:** deixar rasto das ações relevantes para a segurança e permitir que só o administrador o leia.
- **Onde fica:** `kernel/src/audit`, sem `unsafe`. É um anel fixo de 256 registos sob um `IrqSpinLock`. Registar nunca bloqueia nem aloca, por isso qualquer caminho do kernel pode registar.
- **Quem lê:** só quem tem um handle **AUDIT** (tipo 9), lido com `audit_read` (syscall 23).
  - O `init` recebe o único que existe, com `READ|TRANSFER` e sem `DUP`. Pode entregá-lo à aplicação do registo, mas não o pode copiar.
  - Cada handle tem a sua posição de leitura. Ler não apaga nada do anel.
- **Eventos desta versão:**
  - uma syscall que dá `E_PERM` (verificação central no dispatcher, por isso nenhuma escapa);
  - uma quota recusada (MEMORY, canais, processos). É registada onde a recusa acontece: o lugar do processo passou a ser cobrado no início do `spawn::build`, e assim não aparecem registos falsos nem faltam recusas. As recusas pelos limites globais (`MAX_*`) não são registadas, porque não são de nenhum grupo;
  - um spawn bem-sucedido (pid do filho);
  - um processo morto por uma falha (vetor).
  - Os eventos de ficheiros protegidos, rede, permissões e autenticação entram quando essas funcionalidades existirem.
- **Proteções:**
  - **sem endereços do kernel:** o `object` é um número de syscall, um pid, um vetor ou um índice;
  - **a perda nunca é silenciosa:** quando o anel está cheio, escreve por cima do mais antigo, e o leitor atrasado recebe primeiro um registo LOST com quantos perdeu;
  - **repetições agrupadas, mas só antes de serem lidas:** um evento igual ao anterior só incrementa o `count` enquanto nenhum leitor recebeu esse registo. A primeira versão continuava a agrupar depois da leitura. Um atacante podia então fazer uma recusa, esperar que o `init` a lesse e esconder um milhão de tentativas iguais num registo já entregue (revisão de segurança);
  - **limite de recusas por grupo de quota:** 32 registos de `E_PERM` por segundo. O excesso é contado e aparece num registo SUPRIMIDOS antes da recusa seguinte que fica registada. Na primeira versão, uma aplicação que alternasse duas recusas empurrava todos os registos dos outros para fora do anel. Agora precisa de pelo menos 8 s para encher o anel, e os filhos partilham o mesmo limite (D-079). Sem temporizador não há limite;
  - **ler em duas fases:** o `audit_read` copia primeiro e só consome depois de a cópia ter sucesso. Um buffer inválido não faz perder registos.
- **Autoteste em cada arranque** (`[audit]`):
  - as regras do anel numa instância privada: ordem, `seq`, repetições, LOST depois de dar a volta e o formato dos 40 bytes;
  - em Ring 3, um processo escreve por uma cópia só de leitura da CONSOLE (`E_PERM`) e lê o registo pelo seu handle AUDIT. O evento tem de lá estar, com o seu pid e a syscall 5;
  - `audit_read` sobre a CONSOLE dá `E_INVAL`;
  - um buffer do espaço de utilizador que não está mapeado falha a meio da cópia (`E_FAULT`) sem consumir nada. A leitura seguinte ainda vê o evento, e o kernel continua a ler até o encontrar;
  - as regras do limite de recusas e de não agrupar num registo já entregue.
  - Experiências negativas: sem o registo no dispatcher, o teste falha; com o `commit` antes da cópia, também falha.

### D-081 — Fase 16: Poly1305 e AEAD ChaCha20-Poly1305 (2026-11-30, CLAUDE)
No `kitty-crypto` (D-066), educativos e não auditados (D-056). São a base do disco encriptado e da rede segura.
- **Poly1305** (`crypto/src/poly1305.rs`, RFC 8439 §2.5):
  - o acumulador e `r` em cinco limbs de 26 bits, por isso cada produto cabe num `u64`;
  - a redução final, "subtrair p ou não", escolhe com uma máscara e não com um `if`. Não há ramos nem acessos que dependam da chave, da mensagem ou do acumulador;
  - API incremental (`update`, `pad16`, `finish`). O estado guarda a chave e é apagado no `finish` e no `drop`.
- **AEAD ChaCha20-Poly1305** (`crypto/src/aead.rs`, RFC 8439 §2.8):
  - cifra em place;
  - o `open` calcula a tag sobre o texto cifrado, compara-a em tempo constante (`ct_eq`) e **só depois** decifra. Com uma tag errada o buffer não muda: nunca sai texto não autenticado;
  - a chave de uso único do Poly1305 é o bloco 0 do ChaCha20 e é apagada logo a seguir.
- **Testes:**
  - os vetores da RFC 8439 (§2.5.2, e §2.8.2 completo a partir de `tests/crypto/vectors`);
  - 8 vetores de casos-limite gerados com uma referência em Python com inteiros de precisão arbitrária (`acc = (acc + n) · r mod 2¹³⁰−5`): mensagem vazia e blocos parciais, `r` e `s` no máximo, `h` a chegar a `p` e o transporte final para `s`;
  - a mesma tag com qualquer forma de partir a mensagem;
  - recusa de AAD, nonce, tag ou tamanho alterados, com o buffer intacto.
  - O kernel corre os testes de resposta conhecida de ambos no arranque (`[rng] … known-answer tests passed`).
  - **Experiência negativa:** sem a seleção final, só os vetores de casos-limite apanham o erro; o vetor da RFC passa na mesma. Por isso os vetores próprios são obrigatórios.
- **Erro apanhado ao escrever:** na redução parcial, `c · 5` pode passar os 32 bits nos piores valores. Fica em 64 bits.
- **Revisão de segurança:** sem problemas altos nem médios. O revisor recalculou os vetores de forma independente e correu um teste diferencial de 30 000 casos contra uma referência de inteiros de precisão arbitrária. Das notas baixas:
  - a chave de uso único deixou de ter um caminho para "chave a zeros", que tornaria a tag forjável, mesmo sendo inalcançável;
  - as cópias do acumulador na pilha são apagadas no fim do `finish`, com o mesmo cuidado de "best effort" da D-056;
  - o caminho `TooLong` do `open` (~256 GiB) não tem teste direto. Foi verificado analiticamente que o limite coincide com o do `xor_stream`.

### D-082 — Fase 16: SHA-512 (2026-11-30, CLAUDE)
É o hash dentro do Ed25519 (RFC 8032) e o primeiro passo para os binários assinados. Está em `crypto/src/sha512.rs` (FIPS 180-4 §6.4), é educativo e não foi auditado (D-056).
- **Estrutura:** a mesma do SHA-256, com palavras de 64 bits, 80 rondas e blocos de 128 bytes. O comprimento vai em 128 bits no padding. Usa só somas, rotações e operações de bits, por isso corre em tempo constante.
- **Constantes:** não foram copiadas de lado nenhum. Foram calculadas como a norma as define (§4.2.3 e §5.3.5): os primeiros 64 bits da parte fracionária das raízes cúbicas dos primeiros 80 primos e das raízes quadradas dos primeiros 8, com raízes inteiras exatas. Um SHA-512 de referência em Python, feito com essas constantes, coincidiu com o `hashlib` em 302 comprimentos.
- **Testes:**
  - os exemplos NIST: vazio, "abc", a mensagem de 896 bits e um milhão de "a";
  - 11 comprimentos nas fronteiras do padding (111/112 bytes, 1 e 2 blocos), com resultados do `hashlib`;
  - o mesmo digest com qualquer forma de partir a mensagem.
  - O kernel corre o teste de resposta conhecida no arranque.
  - Experiência negativa: com uma constante alterada, 4 testes falham.
- **Revisão de segurança:** o algoritmo está correto; o revisor recalculou as 88 constantes e os vetores de forma independente. Faltava apagar o estado no `drop`, como já faz o SHA-256. No Ed25519, esse estado final é a chave privada expandida. Corrigido.

### D-083 — Fase 16: verificação de assinaturas Ed25519 (2026-11-30, CLAUDE)
É a base dos binários assinados. Está em `crypto/src/ed25519.rs` e `crypto/src/field25519.rs`, é educativa e não foi auditada (D-056).
- **Só verificação.** A chave privada e a assinatura ficam numa ferramenta do host (D-056, INTERFACES). Como todos os dados da verificação são públicos (chave pública, mensagem e assinatura), a aritmética pode demorar tempos diferentes conforme os dados. Isso permitiu código simples e fácil de rever: double-and-add, exponenciação bit a bit e divisão longa binária para reduzir módulo L.
- **Corpo GF(2²⁵⁵−19):** cinco limbs de 51 bits, com produtos em `u128` e 2²⁵⁵ convertido em 19. São precisas três passagens de carry para garantir limbs abaixo de 2⁵¹, que é o que a codificação canónica exige; a terceira foi apanhada ao reler o código.
- **Constantes calculadas, não copiadas:** `d = −121665/121666`, `√−1 = 2^((p−1)/4)` e o ponto base (`y = 4/5`, `x` par).
- **Verificação estrita:**
  - **`S < L`:** sem esta verificação, `S + L` é uma segunda assinatura válida da mesma mensagem (maleabilidade). A experiência negativa confirmou-o: sem ela, a assinatura S + L é aceite;
  - **A e R canónicos e na curva:** `y < p`. O R é comparado **byte a byte** com o ponto recalculado, por isso um R não canónico nunca coincide;
  - **A e R sem ordem pequena:** recusados se `[8]P` for a identidade. Com uma chave de ordem pequena, a equação sem cofator deixa de depender da mensagem. Por exemplo, com A = identidade, R = B e S = 1, a mesma assinatura verificava para **qualquer** mensagem. Foi encontrado pela revisão de segurança e provado com o código real; não era explorável com a chave embutida, mas a verificação dizia-se estrita. Os 8 pontos de ordem pequena ficam nos testes;
  - **equação sem cofator,** `[S]B = R + [k]A`, que a RFC 8032 permite ("sufficient, but not required"). Para binários assinados por nós, as duas formas aceitam as mesmas assinaturas honestas.
  - **Uma assinatura só vale tanto como a origem da chave pública:** ela tem de vir de um sítio de confiança, embutida no kernel. Quem escolhe a chave escolhe o que é aceite.
- **Testes** (`cargo test -p kitty-crypto`, 25 no crate):
  - RFC 8032 §7.1 TEST 1 (também a partir de `tests/crypto/vectors`) e TEST 2;
  - 9 assinaturas válidas, com mensagens de 0 a 500 bytes, geradas com uma referência de inteiros de precisão arbitrária. Essa referência reproduz os TEST 1 e 2, incluindo a chave pública e a assinatura;
  - 7 inválidas: mensagem, R ou S alterados, S + L, outra chave, A não canónico e A fora da curva;
  - os 8 pontos de ordem pequena como A, com a falsificação universal recusada, e como R;
  - R com o sinal trocado e o "−0" como R e como A;
  - S = L e S = 2²⁵⁶ − 1;
  - redução módulo L (L → 0, L + 1 → 1, 2⁵¹² − 1);
  - aritmética do corpo (inversos, p − 1, p recusado).
  - O kernel corre o TEST 1, o TEST 2 e duas recusas em cada arranque. Em debug, o arranque continua a demorar cerca de 13 s.

### D-084 — Fase 16: programas assinados (2026-11-30, CLAUDE + Rodrigo)
O kernel só vai correr programas assinados com a chave da sua própria build.
- **Formato:** o ELF, sem alterações, mais um trailer de 80 bytes no fim: assinatura (64), magic `KITTYSIG` (8), versão 1 (u32), reservado 0 (u32).
  - **Porquê no fim:** os loaders de ELF ignoram bytes depois dos segmentos, por isso não é preciso mexer no ELF nem no linker. A verificação faz-se sobre os bytes exatos que vão ser carregados.
- **Mensagem assinada:** `"kitty-os signed elf v1\0" ‖ SHA-512(ELF)`.
  - **A string no início** (separação de domínio) garante que uma assinatura feita com a mesma chave para outra coisa nunca é aceite como programa.
  - **Assinar o hash** evita copiar um ELF de até 16 MiB para memória contígua no kernel. A segurança passa a depender também da resistência a colisões do SHA-512.
- **Verificação:** estrita (D-083). A chave pública é **só** a que está embutida no kernel; nunca vem do ficheiro nem do user space.
- **Chave privada** (decisão do Rodrigo): **local por máquina**.
  - O xtask gera-a no primeiro build em `build/`, fora do git, e o kernel embute a chave pública correspondente. Com `KITTY_SIGNING_KEY` usa-se outra chave.
  - A CI gera uma chave nova em cada execução.
  - Cada kernel só confia nos programas da sua própria build. O repositório é público e nunca tem chaves privadas.
- **Sem modo de desenvolvimento sem assinatura** (decisão do Rodrigo). Como o build assina sempre, não é preciso abrir exceções, nem existe uma porta que alguém possa esquecer aberta.
- **Em dois PRs**, para o arranque nunca ficar partido:
  1. **este:** o formato, a verificação no kernel e o autoteste `[sign]`, com uma imagem assinada no host por uma chave de teste descartável (a semente não fica guardada e nenhum kernel confia nessa chave);
  2. **o seguinte:**
     - a assinatura Ed25519 no host, em tempo constante, porque usa a chave privada;
     - a geração e o cache da chave no xtask;
     - assinar `/sbin/init` e os programas do initrd;
     - embutir a chave pública;
     - recusar no `init` e no `process_spawn` com `E_BADSIG`.

     Os autotestes do kernel que constroem imagens dentro do próprio kernel não passam pelo loader de ficheiros e não precisam de assinatura.
- **Coordenação com o Codex:** o empacotamento do initrd é dele. O PR seguinte assina no fim do empacotamento, por isso não muda nada na forma como o initrd é feito.
- **Não é Ed25519ph:** é Ed25519 normal sobre uma mensagem curta que já contém o hash. Uma biblioteca Ed25519ph (com `dom2`/`phflag`) não verifica estas assinaturas.
- **Versões futuras:** cada versão tem a sua string de domínio. Qualquer campo do trailer com significado (por exemplo flags) tem de entrar na mensagem assinada, por exemplo `domínio ‖ versão ‖ flags ‖ SHA-512(ELF)`. Hoje a versão e o campo reservado não estão assinados, por isso só se aceita v1 com reservado = 0.
- **Modelo de ameaça atual:** a assinatura não protege contra quem controla a imagem de arranque. O kernel e o initrd vêm juntos, e quem muda um muda o outro e a chave embutida; não há Secure Boot. Ganha valor real com programas carregados de disco gravável. A assinatura também não está ligada ao nome do programa nem a uma versão: qualquer programa da mesma build pode substituir outro, e não há revogação.
- **Regras para o PR seguinte** (revisão de segurança):
  - **Recusa imposta pelo tipo:** um `VerifiedImage` que só `signed::verify` constrói, e o `spawn` e o `spawn_from_kernel` só aceitam esse tipo. Os autotestes que constroem ELFs dentro do kernel usam um construtor com nome explícito, visível só em `proc`. Nada de uma flag booleana dentro do `spawn`.
  - **O loader recebe só a parte ELF,** nunca a imagem com o trailer. Assim um segmento nunca pode apontar para bytes não assinados.
  - **Verificar e carregar a partir do mesmo buffer do kernel** (`read_file`), nunca de memória partilhada.
  - **Ler primeiro os 80 bytes do fim,** para recusar barato antes de alocar 16 MiB. Contar o custo do hash e da verificação no `process_spawn`, que se pode chamar em ciclo.
  - **Sem chave embutida, o build falha.** Nunca usar uma chave de reserva. Verificar que a chave embutida não é a de teste e reconstruir quando a chave muda, para não ficar com uma chave antiga por causa do mtime.
  - **`KITTY_SIGNING_KEY` é um caminho para o ficheiro,** nunca a semente. A chave da CI nunca vai para artefactos nem caches, e o ficheiro é criado com permissões restritas.
  - **Assinar todos os ELF do initrd,** e ter um teste que prove que um programa sem trailer é recusado pelo `process_spawn` real com `E_BADSIG`.

- **Parte 2 (2026-12-01), como ficou:**
  - **Assinatura no host:** `kitty_crypto::ed25519::{public_key, sign}`, só com a feature `sign` (o xtask liga-a; o kernel nunca). Tempo constante: a multiplicação escalar soma em todos os bits e escolhe com uma máscara, e a redução mod L e `r + k·a` não têm ramos sobre os valores. Validada com os vetores RFC 8032 TEST 1–3, e cada assinatura é verificada pelo próprio xtask antes de ser escrita.
  - **Feature `sign` e o kernel:** o `cargo xtask` constrói o kernel sem ela. Um `cargo build --workspace` pode unificá-la também no kernel, mas aí é só código morto, sem segredo nenhum.
  - **Aleatoriedade da chave:** `/dev/urandom` em Unix. No Windows, o CSPRNG do .NET através do PowerShell, porque a biblioteca padrão não o expõe e não queremos crates novos nem `unsafe` no xtask.
  - **Chave:** `build/signing/ed25519.seed` (32 bytes; em Unix pasta 0700 e ficheiro 0600, e uma chave legível por outros é recusada, como no ssh; no Windows uma ACL só do utilizador, com `icacls`, antes de escrever a semente). A chave nova é escrita num ficheiro temporário e publicada com um hard link, por isso nunca fica um ficheiro meio escrito ou o caminho em `KITTY_SIGNING_KEY`. A chave de teste do autoteste `[sign]` é recusada no xtask e numa asserção em tempo de compilação no kernel.
  - **Desvio da regra "sem chave, o build falha":** o `cargo xtask` falha sempre sem chave, mas o `cargo build`/`clippy` direto (CI de lint, IDE) compila um kernel **sem chave confiável**, que recusa **todos** os programas (`NoTrustedKey`). É falha fechada, nunca uma chave de reserva. Uma chave mal formada em `KITTY_SIGNING_PUBKEY` falha o build. O `option_env!` faz o cargo reconstruir o kernel quando a chave muda.
  - **Recusa imposta pelo tipo:** `VerifiedImage` só sai de `signed::verify_trusted` ou de `VerifiedImage::kernel_built` (visível só em `proc`, para as imagens que os autotestes constroem no kernel). O `spawn_test_from_kernel` passou a ser só de `proc`.
  - **Ordem no `read_executable`:** primeiro os 80 bytes do fim (um ficheiro sem trailer é recusado sem alocar), depois o ficheiro todo para um buffer do kernel, e a verificação e o loader usam esse mesmo buffer.
  - **Custo:** um programa sem trailer custa uma leitura de 80 bytes. Um programa com trailer custa a cópia (já existia), o SHA-512 e uma verificação Ed25519.

### D-158 — Descodificar relatórios USB HID boot na Fase 11 (2026-12-01, CODEX)

O crate interno `kitty-usb-hid` trata dos relatórios boot de teclado e
rato, sem dependências nem `unsafe`. A separação permite validar os
relatórios no host e em Miri antes de ligar um controlador USB. A
enumeração, a seleção do protocolo boot, o transporte e a tradução
para INPUT ficam nas camadas que comunicam com o dispositivo.

O teclado compara as teclas e os modificadores com o último relatório
válido. A ordem ou duplicação de usages no array não gera eventos.
Rollover e relatórios inválidos conservam o estado anterior e a
desligação física permite largar as teclas desse estado.

Referência [USB HID 1.11, apêndice B](https://www.usb.org/document-library/device-class-definition-hid-111).


### D-166 — Teclas físicas separadas das admitidas por foco (2026-12-04, CODEX)

Os atalhos confiáveis têm de reconhecer modificadores mantidos desde outra
janela, enquanto a aplicação nova não os pode receber. KeyboardFocus guarda
estado físico e admissões separados, em bitmaps fixos, e retira o foco ao
intercetar Alt+Tab/SAK. A perda do fluxo não permite saber quais as teclas
fisicamente premidas: todos os códigos ficam bloqueados até uma libertação,
uma escolha conservadora que pode engolir o primeiro gesto após a perda.
O alvo genérico é escolhido por política confiável e deve incluir cliente e
geração; não há RPC de foco. O estado é independente de transporte/layout,
sem alocação ou I/O. kitty-gfx passa a usar apenas os identificadores físicos
do crate interno kitty-ps2, sem copiar números do enum ou executar o driver.
Sem crates externos ou unsafe novos. Testes host/Miri e fuzzing com ASan;
integração de Ring 3, rato e compositor executável continuam pendentes.


### D-167 — Captura do gesto inteiro e cena confiável limitada (2026-12-04, CODEX)

Engolir só o botão inicial ainda permitiria que arrasto/libertação chegassem
à aplicação errada. PointerRouter conserva captura da aplicação, controlo
confiável ou captura muda até uma máscara completa de botões neutra. Uma
mudança de foco, SAK, perda ou alvo destruído não transfere o gesto para uma
janela nova. T inclui cliente e geração; a cena fornece geometria e tempos
confiáveis, nunca pedidos de posição do cliente. A guarda compara o tempo
do evento com a última mudança, incluindo exposição, e recusa tempos futuros.
A pilha de desenho passa de 32 a 96 janelas para coincidir com 24 × quatro
na D-077 e com o limite do router. O teste de cena completa compara os dois
hit-tests. Memória fixa, sem novos crates ou unsafe; validação no host/Miri
e fuzzing com ASan. Política completa da cena e compositor Ring 3 pendentes.


### D-168 — Cena autoritativa e timestamps de fronteira de foco (2026-12-04, CODEX)

Filtros isolados não sabem quando um evento estava na fila antes da troca
de foco nem quem deve atualizar exposição. WindowScene possui metadados,
ordem, identidades, foco e os dois filtros, sem recursos gráficos ou canais.
Usa o tempo original para classificar input e now confiável para mudanças;
empates com a fronteira são bloqueados por serem ambíguos em relógios por
ticks. Só a SAK atravessa o filtro de teclas antigas. Capturas mudas também
se aplicam ao entrar/sair do overlay, impedindo reinterpretar um gesto antigo
como clique confiável. ClientId global nunca volta a ser emitido; gerações
retiradas de cada slot permanecem registadas. Exposição é conservadora por
interseção de frames inferiores, sem interpretar alfa do cliente. Foco,
fallback, topo e exceção da primeira janela seguem D-077. Memória fixa,
sem unsafe ou crates externos novos. A cena não substitui buffers, transporte,
layout, render da UI ou validação de compositor executável em Ring 3.

### D-169 — Dispatcher limitado e posse de recursos D-077 (2026-12-05, CODEX)

Ligar o protocolo diretamente a syscalls e desenho dificultaria testar o
fecho dos handles em caminhos adversos. O crate interno kitty-compositor,
no_std e sem unsafe, recebe backends com posse por traits e junta sessões,
buffers e cena. Reserva a tabela de 24 clientes uma vez com try_reserve_exact,
sem alocar por mensagem; o allocator e os adaptadores nativos ficam para
o executável. O dispatcher consulta metadados reais, aplica direitos
exatos, limita cada ronda, respeita respostas pendentes e desliga clientes
em falhas fatais. Envios bloqueados sinalizam retry com timeout, incluindo
E_AGAIN; a espera omite leituras bloqueadas por contrapressão. Clock no fim
da mudança de foco/UI fecha a lacuna de preempção; pedidos de fundo não
adiam input do foco. Clock inválido impede continuar com tempos antigos.

COMMIT permanece pendente: não se inventa uma apresentação nem se liberta
um buffer que o DISPLAY não confirmou. A transação futura também deve
ligar a proteção contra cliques à visibilidade efetiva. Não é ainda um
compositor executável, e KEY não produz caracteres sem layout por destino.
Só dependências internas kitty-gfx/kitty-syscall; o fuzzer referencia os
mesmos crates, sem acrescentar bibliotecas externas.

### D-170 — Conclusão síncrona de buffers após apresentação (2026-12-05, CODEX)

Um ACK separado poderia confirmar um buffer antigo, de outra janela ou
que ainda não apareceu. present_with conserva a posse exclusiva do servidor
e fornece uma Frame imutável com seleção local por janela. Só o callback
confiável pode selecionar buffer(target), e só o seu Ok, depois de concluir
DISPLAY, permite consumir essas submissões. Sem recibo público que sobreviva
à chamada. A seleção repetida é idempotente; metadados e displayed não
consomem pendentes. RELEASE precede FRAME_DONE com clock final confiável.

Uma falha do backend conserva slots, mapeamentos e eventos anteriores,
mas invalida todo o ecrã: uma cópia física parcial não pode ser desfeita
pela biblioteca e o retry tem de repintar. Janelas ignoradas, segunda
submissão inicial e dano de disconnect continuam pendentes. Clock final
inválido fecha recursos e não inventa timestamp/ACK. Memória fixa por quadro,
sem novas dependências ou unsafe. As obrigações do callback e da leitura
concorrente de MEMORY têm de ser impostas pelos adaptadores nativos; esta
API e os ensaios host/Miri/fuzz não substituem o renderer/DISPLAY em Ring 3.
Carimbar visibilidade real e bloquear input até a UI aparecer permanece
obrigatório antes do executável. Texto com múltiplos escalares aguarda #257.

### D-171 — Visibilidade confirmada e espera de input por quadro (2026-12-05, CODEX)

Um timestamp de mutação não prova que os pixels chegaram ao ecrã. Com
preempção/desenho atrasado, a guarda de 500 ms podia expirar antes de a
janela aparecer e KEY podia ir para um foco ainda invisível. PointerWindow
passa a ter presented=false até o apresentador confiável concluir a cena.
WindowScene::presented carimba apenas janelas alteradas e sela a fronteira
global de foco/UI, incluindo a SAK e perda de input. Até lá, só se atualiza
estado físico/quarentena/SAK e cursor/máscaras, sem input de app ou controlos
confiáveis. A UI ainda não apresentada não pode ser selecionada/fechada.

A confirmação acontece depois do Ok e do clock final de present_with, antes
de limpar dano e enfileirar ACKs. Uma alteração nova durante ACKs não fica
certificada por esse quadro. Fundo sem troca de foco não bloqueia teclas de
outro cliente, e quadros sem mudanças não prolongam a guarda. O primeiro
clique de foco conserva a exceção à subida programática; a captura muda
impede herdar o gesto. Captura de app com geometria pendente é cancelada;
um arrasto confiável já iniciado pode continuar na mesma decoração, sem
ativação adicional. Fechar o overlay expõe toda a cena de aplicações e
rearma a guarda também das janelas de fundo que ficaram imóveis. As fixtures antigas apresentam explicitamente, sem
modo permissivo. Sem unsafe, dependências ou ABI novos. A implementação
nativa tem de cumprir o Ok após os pixels e servir dano/UI mesmo sem COMMIT;
essa validação de hardware permanece pendente.

### D-172 — Renderer privado, nomes completos e dano efetivo (2026-12-05, CODEX)

Compor diretamente de slices imutáveis sobre MEMORY escrita por outro
processo prometeria uma imutabilidade inexistente. PixelSource copia para
blocos privados de até 512 B, com metadados já validados e erro atribuído ao
WindowTarget. O renderer trata os bytes apenas como BGRA, compõe alfa nas
regiões de dano e desenha barra/decor/nome confiável fora do conteúdo.

PSF2 fornece aliases Unicode e índices; uma passagem constrói a cache fixa
de 128 índices para o charset do protocolo. O nome é medido em escalares
com padding e nunca cortado/substituído. Só o título não confiável pode
ser recortado e usar `?`; a fonte tem de fornecer esse glifo. A paleta é a
de IDENTITY.md, com estilo próprio para o nome e contorno de foco.

O backbuffer privado é reservado uma vez de forma falível, até 64 MiB.
RenderedFrame empresta superfície e regiões efetivas: a primeira imagem ou
recuperação exige cópia completa, mesmo com dano parcial da cena. Erro
parcial invalida a cache e não expõe superfície completa. Não há alocação
por quadro no renderer. Render não é apresentação: o callback tem de copiar
as regiões efetivas e só depois devolver Ok. UI ativa é recusada até haver
renderer/controlos confiáveis; não se certifica um placeholder. Sem unsafe
ou crates externos. kitty-ps2 é apenas dependência interna de testes para
ativar a SAK com códigos físicos nomeados. Native MEMORY/DISPLAY, fontes
reais/TrueType, cursor, allocator e Ring 3 permanecem por validar/ligar.

### D-173 — Cursor próprio no renderer da cena (2026-12-05, CODEX)

O renderer reutiliza Cursor da biblioteca gráfica, com sprite original
constante 16×16 e hotspot (0,0), escala 1:1. Não há pedido D-077 para mudar
imagem, hotspot ou visibilidade. WindowScene expõe só a posição já aceite
e limitada pelo router; começa oculta e volta a None em perda de input.
O renderer desenha-o acima da barra e acrescenta limites antigos/novos ao
dano efetivo. Cursor::draw_in_local traduz coordenadas para canvases de
regiões, sem alterar draw_in usado por canvases do ecrã completo.

needs_render(scene) inclui mudanças só do cursor, para o ciclo não depender
apenas do dano das janelas. Deve ser combinado com has_pending_frames para
concluir submissões sem dano. Não há alocação por movimento/quadro, unsafe,
dependência nova ou mudança de ABI. DISPLAY/ciclo nativos, escala e recursos
configuráveis, UI SAK e validação física continuam pendentes. A alocação e
cópia de apresentação continuam com os contratos D-172/D-170.

### D-174 — Seletor SAK opaco e controlos da última apresentação (2026-12-05, CODEX)

A UI congela até 96 WindowTarget ao abrir, por ordem topo→fundo. Pedidos
de fundo não mudam as linhas; janela removida deixa linha desativada.
Paginação, clique na linha e Voltar são controlos do compositor, sem pedido
de cliente que os injete. Cada ação reverifica a identidade completa, sem
retargetar um índice reciclado. Reabrir é a atualização inicial da lista.

O renderer desenha ecrã opaco só com metadados, nunca lê/adota buffers de
aplicações ocultas. Nomes completos, títulos separados/omitidos em modo
compacto, cabeçalho/rodapé de 15 pixels e largura mínima 92. Layout
candidato privado no Frame só é publicado após Ok do backend e clock final.
Falha ou callback sem candidato desativa controlos; mudar página exige nova
pintura. Eventos <= fronteira temporal são rejeitados, mas repintar controlos
idênticos conserva captura/tempo para pedidos de fundo não cancelarem gestos.
Clique esquerdo após neutralidade, solto no mesmo controlo; extra botões e
perda de input cancelam. Fecho restaura a barreira de apresentação da cena.

needs_presentation(renderer) inclui COMMIT sem dano fora da UI; enquanto
ocultos os buffers permanecem pendentes sem repor dano nem girar em vazio.
Sem alocação por evento/quadro/página, unsafe, crate ou ABI novos. Teclado,
refresh explícito e CLOSE_REQUEST na UI, fontes reais, Ring 3, backends
nativos, hardware e revisão completa da Fase 13 continuam pendentes.
