# Drivers do kitty-OS

## UART 16550A

`kitty-uart` recebe um `PortBlock` exclusivo que começa na base da UART.
O acesso usa offsets a partir dessa base, de acordo com o contrato do
HAL. O controlador tem de estar identificado antes da configuração.

| Offset | Registo ou função |
|---|---|
| 0 | RBR para receber e THR para transmitir, ou byte baixo do divisor com DLAB ativo |
| 1 | IER para as fontes de interrupção, ou byte alto do divisor com DLAB ativo |
| 2 | FCR para ativar e limpar as FIFOs |
| 3 | LCR para escolher o formato da linha e alternar DLAB |
| 4 | MCR para as linhas de controlo, incluindo DTR e RTS |
| 5 | LSR para consultar o estado da transmissão e da receção |

`configure` seleciona 8 bits de dados, sem paridade e um bit de paragem
(8N1). Desativa as fontes de IRQ no IER antes de ativar DLAB para escrever
o divisor. A taxa em baud é a frequência do relógio a dividir por 16 e
pelo divisor. Numa UART com relógio de 1,8432 MHz, o divisor 1 seleciona
115 200 baud. A configuração limpa as FIFOs e ativa DTR e RTS, com OUT2
desligado. O chamador mantém a linha de IRQ mascarada durante a operação.

`try_write` escreve um byte se o THR estiver vazio e devolve `false` se
estiver ocupado. `try_read` devolve `None` quando não há dados. Cada
chamada consulta o LSR uma vez e transfere no máximo um byte. Uma leitura
do LSR pode limpar flags de erro, por isso o driver guarda as que observa
durante a transmissão para a operação seguinte de receção. Um erro de
paridade, de trama ou um sinal de *break* faz descartar o byte afetado. O
*overrun* indica que se perdeu um byte novo e preserva os bytes em fila.

A consola série de arranque usa a COM1. O driver de receção usa
a concessão exclusiva COM2 e IRQ 3.

```sh
cargo test -p kitty-uart --locked
cargo miri test -p kitty-uart --locked
cargo build -p kitty-uart --target x86_64-unknown-none --release --locked
```

Os testes simulam as respostas do `PortBlock` e confirmam a ordem dos
acessos, o tratamento das falhas e a preservação dos bytes ainda em fila.
[Referência dos registos TL16C550C](https://www.ti.com/lit/ds/symlink/tl16c550c.pdf)

### Interrupções de receção da UART

O offset 2 devolve o registo IIR numa leitura e continua a selecionar
FCR numa escrita. O IIR indica se há uma interrupção e qual a fonte
de maior prioridade. O driver distingue dados, timeout e erros de linha.

`set_receive_interrupts(true)` ativa no IER apenas dados de receção e
estado de linha. Depois ativa OUT2 no MCR, que liga a saída de IRQ na
UART de um PC. Para desligar, fecha esse caminho e limpa o IER. Se
uma escrita falhar ao ativar, tenta as duas operações de desativação.
O chamador mantém a linha do controlador mascarada em caso de erro.

O driver testa dois valores no registo scratch antes de configurar a
COM2. O handler consulta `interrupt_cause()` e chama `try_read()` até
esvaziar a FIFO ou atingir o limite de 64 operações. Ao atingir o limite,
rearma a fonte para que um controlador por flanco também volte a
entregar a interrupção. O núcleo envia o EOI.

```sh
cargo xtask test-uart --release
cargo xtask test-uart --release --bios
cargo xtask test-uart --release --features xapic
```

O QEMU recebe duas sequências pela COM2. O processo de teste espera pela
confirmação da primeira antes de enviar a segunda. A COM1 guarda o log
de diagnóstico e a CI cobre também o arranque sem COM2.

## Transição para I/O APIC e xAPIC

A feature `xapic` liga os drivers aos blocos de registos concedidos pelo
núcleo. O controlador lê a MADT, resolve os overrides ISA e configura
rotas Fixed dirigidas ao CPU de arranque. No QEMU, IRQ0 usa GSI 2.

Antes da mudança, verifica rotas especiais do firmware, intervalos GSI,
configuração NMI e interrupções pendentes. Ativa o SVR antes de desmascarar
LINT1 e mascara o caminho ExtINT de LINT0 antes de entregar o controlador
a `arch::irq`. O núcleo regista o handler antes de desmascarar cada linha
e envia o EOI pelo LAPIC depois do handler.

A mudança é feita uma vez no arranque. Topologias recusadas conservam o
PIC. Uma falha de escrita restaura os registos locais alterados, com o
vetor espúrio reservado 0xff. Uma restauração que falhe termina o arranque.
A capacidade de hardware filtra todos os acessos e o driver usa Rust seguro.

```sh
cargo xtask test --features selftest-xapic
cargo xtask test --bios --release --features selftest-xapic
```

O teste exige o nome do controlador APIC e duas confirmações de EOI.
O marcador antigo do autoteste PIT ainda menciona o PIC no núcleo.
A feature fica opcional enquanto as integrações dos outros drivers são revistas.

A CI também corre `cargo xtask test --features selftest-xapic-no-madt`.
Só neste modo de teste, a entrada do driver recebe uma MADT ausente
simulada. O ensaio exige o marcador da simulação, a seleção do PIC e
a entrega de dois IRQ0. A descoberta ACPI do núcleo corre normalmente.

A matriz também arranca com a feature `selftest-xapic` e o ACPI
desativado no QEMU. Em BIOS usa `pc,acpi=off` e exige `NoRsdp`.
Em UEFI usa `q35,acpi=off` e aceita `NoMadt` ou `NoRsdp`. Nos dois
modos, o PIC tem de permanecer ativo e o timer tem de entregar dois IRQ0.

### Verificar o timer do Local APIC

`selftest-lapic-timer` reserva um vetor local do #51 e programa o
contador da LVT em modo one-shot. O primeiro handler rearma o contador.
O segundo mascara e pára o timer antes de libertar o vetor. A série só
confirma o resultado depois de o núcleo enviar EOI para a segunda
interrupção. O ensaio usa uma contagem curta para o QEMU.

```sh
cargo xtask test --features selftest-lapic-timer \
  --expect '[apic] two local timer deliveries acknowledged'
```

## Temporizador PIT 8254

O canal 0 do PIT divide o relógio nominal de 1 193 182 Hz e sinaliza a
linha ISA IRQ0 quando o período acaba. O driver `kitty-pit` recebe o bloco
de portas de `legacy::claim(LegacyDevice::Pit)`. Escreve `0x34` na porta
`0x43` para selecionar o canal 0, modo 2 e contagem binária. A seguir escreve
os bytes baixo e alto do divisor, por esta ordem, na porta `0x40`.
Um divisor de 65 536 é codificado como dois bytes a zero.

`Period::from_divisor` aceita de 2 a 65 536, inclusive. `Period::from_hz`
arredonda pedidos entre 19 e 596 591 Hz ao período mais próximo. Por
exemplo, um pedido de 100 Hz usa um divisor de 11 932. Um consumidor que
contabilize tempo deve usar a razão `divisor / INPUT_HZ` em segundos por
tick, com a precisão permitida pelo relógio físico.

Programe o PIT com IRQ0 mascarado e mantenha a concessão de portas
enquanto o canal estiver em uso. Uma escrita recusada pode deixar o canal
parcialmente configurado. Só registe o handler depois de concluídas as
três escritas. O controlador pode entregar um IRQ que já estava pendente
quando se desmascara a linha. O núcleo confirma cada interrupção (EOI)
depois de o handler regressar.

`Pit::stop` escreve `0x30` no registo de controlo. O modo 0 leva a
saída a zero e aguarda um novo contador, pelo que o driver pode parar
os impulsos ou voltar a programar o período. Mascare IRQ0 antes da
paragem e trate no controlador qualquer interrupção já pendente.

`cargo test -p kitty-pit --locked` verifica a ordem das escritas, o
arredondamento, os limites e as escritas recusadas através de `PortBlock`
simulado. No arranque, o PIT programa 100 Hz e o handler de IRQ0 chama
`sched::tick()`. O núcleo confirma a interrupção antes de decidir se
troca de thread. Os autotestes `selftest-irq-pit` e `selftest-preempt`
reclamam o PIT para os seus próprios cenários.

O autoteste do núcleo programa o PIT e confirma dois IRQ0 pelo PIC.
A segunda entrega verifica que o reconhecimento da primeira libertou a
linha. A CI executa o teste em BIOS e UEFI, em debug e release.

```sh
cargo xtask test --features selftest-irq-pit --expect 'hardware IRQ0 (PIT) delivered twice'
cargo xtask test --features selftest-pit-driver --expect '[pit] driver preempted a busy thread twice'
```

## Temporizador LAPIC do scheduler

A opção `lapic-scheduler-timer` seleciona o temporizador LAPIC no CPU de
arranque quando o controlador xAPIC está disponível. Programa primeiro a
entrada do temporizador local em modo one-shot, com a interrupção mascarada
e o divisor em 16. Usa o PIT a cerca de 200 Hz como referência, também com
IRQ0 mascarado. Um comando de latch (`0x00` na porta `0x43`) permite ler os
dois bytes de uma só amostra na porta `0x40`, mesmo quando o contador avança
entre as duas leituras.

O driver mede dois períodos completos do PIT com três amostras do contador
local. Limita as leituras por transição e as repetições da medição. Rejeita medições sem
progresso, instáveis ou fora do intervalo do registo. Liberta o PIT e, se
a medição for válida, carrega o período calculado para 100 Hz no LAPIC.
Regista o handler antes de desmascarar a interrupção local. O handler chama
`sched::tick()` e o núcleo confirma a interrupção antes de trocar de thread.

Se faltar um xAPIC utilizável ou a calibração falhar, o PIT conduz o
scheduler via IRQ0. Se a paragem do LAPIC falhar após um erro de configuração,
o arranque termina para evitar ativar uma segunda fonte de ticks.
O PIT também é a fonte predefinida quando a opção não está ativa.

```sh
cargo xtask test --features selftest-lapic-scheduler \
  --expect '[lapic] driver preempted a busy thread twice'
```

O teste mantém uma thread ocupada e exige duas interrupções da fonte
selecionada com trocas efetivas de thread. A CI também arranca com ACPI
desativada e verifica as mesmas trocas pelo PIT através do PIC.

## Teclado PS/2

O crate `kitty-ps2` descodifica os bytes do teclado em Set 2. O prefixo
`E0` identifica teclas estendidas, como as setas e o Alt direito. `F0`
indica uma libertação. A tecla Pause sem modificadores tem uma sequência
própria e gera um evento momentâneo. Os Shift de preenchimento que podem
acompanhar Print Screen ficam de fora dos eventos. [Referência QEMU](https://github.com/qemu/qemu/blob/v8.2.2/hw/input/ps2.c)

`Decoder::push` recebe um byte e devolve um `KeyEvent` quando completa
uma tecla reconhecida. `KeyCode` identifica a posição física, incluindo
a tecla ISO adicional dos teclados portugueses. A camada de input pode
aplicar o layout e associar o timestamp depois da descodificação.

### Ligação ao controlador

O transporte i8042 lê o estado na porta `0x64` e recolhe os dados na
porta `0x60` quando há um byte disponível. A inicialização do transporte
seleciona Set 2 e desliga a tradução do i8042. O kernel reclama as portas
e regista o handler em `devices::init`, antes de ativar as interrupções.
O handler recolhe um byte de cada vez. `Keyboard` encaminha os bytes do
teclado para o descodificador e guarda os eventos numa fila de 64 entradas.
Um erro de paridade ou timeout no teclado descarta o prefixo. A fila
sinaliza `Lost` em caso de erro ou lotação, para o consumidor limpar o
estado das teclas premidas. [Contratos do núcleo](INTERFACES.md)

O caminho do controlador até aos eventos está ligado. A entrega dos
eventos a aplicações depende da camada de input.

### Teclado português para a consola

`PortugueseKeyboard` aplica um layout ISO PT-PT aos eventos físicos.
As duas teclas Shift funcionam separadamente, o Caps Lock alterna no
primeiro evento de pressão e o Alt direito permite escrever símbolos
como `@` e `€`. As teclas mortas combinam os acentos mais comuns com a
letra seguinte. Um evento `Lost` repõe os modificadores e descarta o
acento pendente.

`ConsoleBytes` transporta de uma vez o carácter UTF-8, o resultado de
uma composição ou a sequência de edição da secção 6 do PR #52. Este
layout cobre a escrita alfanumérica. O Num Lock, os LEDs e a seleção
de layout ficam para passos seguintes. A entrega em funcionamento
normal requer `console::input_push` no núcleo.

### Testar

```sh
cargo test --locked -p kitty-ps2
rustup component add miri
cargo miri test --locked -p kitty-ps2
cargo build --locked --release -p kitty-ps2 --target x86_64-unknown-none
cargo xtask test-keyboard
```

Os testes abrangem os códigos de pressão e libertação, repetições,
teclado ISO, teclas estendidas e recuperação após sequências inválidas.
Também percorrem os 256 valores de byte em cada estado do descodificador.
`test-keyboard` envia `A`, seta para cima e a sequência física de `é`.
Verifica as pressões, as libertações e os bytes de consola produzidos
pelo layout através de IRQ1. `--bios` e `--release` mudam o firmware e
o perfil.

`test-keyboard` envia `A` e seta para cima ao QEMU e confirma a pressão e
libertação de ambas. `--bios` e `--release` mudam o firmware e o perfil.

`test-keyboard` e `test-mouse` aceitam `--expect` para exigir um
marcador da série antes de injetarem os eventos. A CI exige o marcador
do PIC nos dois testes. Num ramo com a feature `xapic`, o mesmo ensaio
pode selecionar e verificar o controlador APIC:

```sh
cargo xtask test-mouse --release --features xapic \
  --expect '[irq] interrupts enabled (controller: I/O APIC + xAPIC)'
```

## Cabeçalhos de configuração PCI

`kitty-pci` descodifica um slice imutável de bytes little-endian e exige
os primeiros 64 bytes do cabeçalho convencional. Os primeiros dois bytes
contêm o identificador do fabricante. `0xffff` indica função ausente.
O byte em `0x0e` distingue um dispositivo de tipo 0 de uma ponte de
tipo 1 e guarda ainda a indicação de multifunção no bit 7.

Os dois tipos expõem identificadores, classe, revisão, estado e valores
de interrupção. O layout do dispositivo inclui seis BARs e os
identificadores de subsistema. O da ponte inclui dois BARs e os números
de barramento primário, secundário e subordinado. Os BARs são valores
brutos. Qualquer acesso a recursos depende de validação e de concessão
pelo núcleo. [Mapa de registos PCI](https://github.com/torvalds/linux/blob/v6.12/include/uapi/linux/pci_regs.h)

Se o estado anunciar a lista de capacidades convencional, o descodificador
segue os links a partir do offset guardado em `0x34`. Lê o identificador
e o link seguinte de cada entrada. O iterador expõe o identificador e a
posição atual. Valida o alinhamento de quatro bytes, a presença dos dois
bytes no slice e a ausência de repetições. Pode visitar até 48 offsets
distintos. Um link 0 termina a lista normalmente. Um offset inválido,
uma repetição ou uma entrada incompleta terminam-na com erro.

A enumeração em hardware depende de um contrato de acesso à configuração.
O tipo 2 CardBus, a interpretação de cada capacidade e o espaço PCIe
estendido ficam para etapas seguintes.

```sh
cargo test -p kitty-pci --locked
cargo miri test -p kitty-pci --locked
cargo build -p kitty-pci --target x86_64-unknown-none --release --locked
```

### Interpretar os BARs

`ConfigSpace::bars()` percorre os seis registos de um dispositivo ou os
dois de uma ponte. Distingue endereços de I/O, memória de 32 bits e
memória de 64 bits. Neste último caso, consome o registo seguinte
como metade alta. Uma palavra zero é omitida, pois o snapshot não
distingue um BAR ausente de um BAR de memória sem endereço atribuído.

Encodings reservados ou antigos e pares de 64 bits incompletos
produzem um erro com a posição. O resultado descreve o endereço lido
e o atributo de prefetch quando presente. O tamanho e o acesso ao
recurso dependem de descoberta e validação próprias.

## Registos e geometria NVMe

`ControllerCapabilities::from_cap` descodifica o registo CAP para um
controlador PCIe com páginas de 4 KiB e o conjunto de comandos NVM.
Expõe o limite de entradas das filas de I/O e calcula o intervalo desde
o início do BAR0 até ao último doorbell necessário. `doorbells` só
devolve os dois offsets de uma fila se ambos os registos de 32 bits
couberem na janela concedida. O núcleo continua responsável por validar
o intervalo contra a tabela MSI-X e o PBA (#194).
[Especificação NVMe Base 2.2, figura 36](https://nvmexpress.org/wp-content/uploads/NVM-Express-Base-Specification-Revision-2.2-2025.03.11-Ratified.pdf#page=75)

### Geometria dos namespaces

`kitty-nvme` interpreta a resposta Identify Namespace do conjunto de
comandos NVM. Valida os 4096 bytes, a capacidade e o índice do formato
LBA ativo, incluindo os formatos adicionais. O tamanho anunciado
em NSZE dá o limite dos endereços, também quando o aprovisionamento
é fino, e tem de caber no comprimento em bytes do leitor de setores.
São aceites setores de 512, 1024, 2048 e 4096 bytes sem
metadados nem informação de proteção. [Especificação NVM Command Set, figuras 114 e 176](https://nvmexpress.org/wp-content/uploads/NVM-Express-NVM-Command-Set-Specification-Revision-1.2-2025.08.01-Ratified.pdf)

A fila administrativa possui SQ/CQ de oito entradas e uma página de
Identify numa concessão de 12 KiB. Só há um comando pendente. Verifica
fase, CID, SQID, SQHD e estado antes de copiar os 4096 bytes para o destino.
Timeout, erro de DMA/MMIO ou conclusão inválida exige teardown; não se
reutiliza uma fila com um comando possivelmente pendente. A saída fica
intacta em erro. `create_io_queues` negoceia um par e cria CQ 1/SQ 1, com duas a oito
entradas conforme CAP. `ReadQueue` possui outra concessão de 12 KiB e
lê um setor nativo de cada vez, entre 512 e 4096 bytes. As duas filas
usam o mesmo transporte de comandos e validação das conclusões. Erros
parciais de criação exigem desativar o controlador e recuperar ambas as
concessões. A feature opt-in `nvme-disk-fs` conserva o controlador e permite a montagem VFS descrita abaixo.

`cargo xtask test-nvme-admin [--release] [--bios]` cria um disco sintético
só de leitura de 2 MiB. Em QEMU com `msix-exclusive-bar`, executa quarenta
Identify Controller/Namespace, confirma a geometria e reutilização dos
anéis, desativa o controlador, devolve DMA e confirma a retirada PCI.
Verifica separadamente a recusa do BAR partilhado, com bus mastering
desligado. QEMU 8.2 não permite separar o BAR: o runner anuncia o caso
DMA indisponível e verifica a recusa; os testes host/Miri correm na CI.
Os quatro modos BIOS/UEFI debug/release são exercitados localmente em QEMU 10.
`cargo xtask test-nvme-read [--release] [--bios]` executa ainda leituras
em fixtures de 512 e 4096 bytes por setor. Lê doze setores duas vezes,
o último setor vazio e testa LBA/tamanho inválidos sem alterar a saída.
Confirma a libertação das duas concessões após disable. Os testes host/Miri
incluem LBA acima de 32 bits, capacidade mínima das filas, todos os quatro
tamanhos nativos, falha de criação de CQ/SQ e recusa de conclusões da fila errada.

`cargo xtask test-nvme-storage [--release] [--bios]` percorre NVMe →
ReadSectors → SectorReader → GPT → FAT32/VFS com setores nativos de
512 e 4096 bytes em QEMU com BAR exclusivo. Verifica a leitura do ficheiro fragmentado KITTY.TXT,
a listagem, o fim do ficheiro e um ficheiro partilhado que conserva a
montagem. Inclui GPT primária, recuperação só pela cópia de reserva e
assinaturas inválidas nas duas cópias. O caso inválido só causa o pânico
esperado depois do marcador de teardown e da contagem DMA inicial reposta.
O adaptador valida o intervalo completo antes de emitir leituras e limita
cada comando a um setor; um erro posterior pode deixar os setores anteriores
preenchidos, conforme o contrato ReadSectors. A montagem deste ensaio é
local ao autoteste. QEMU 8.2 executa o caso de recusa do BAR partilhado. QEMU recente testa os dois tamanhos com GPT primária, de reserva e
inválida, além da recusa do BAR partilhado.

`python3 tests/storage/make_fixture.py --raw --sector-bytes 4096 disk.img`
gera uma imagem de teste esparsa. O gerador aceita setores de 512, 1024,
2048 e 4096 bytes e mantém 512 como valor por omissão. O teste de host em
`cargo test -p xtask --test storage_fixture --locked` lê os quatro tamanhos
com os parsers reais, sem precisar de QEMU.

Não contorna a proteção MSI-X; a integração do caso partilhado depende de #194.
O teste é opt-in (`selftest-nvme-admin` e `qemu-exit`), sem alterar o arranque normal.

```sh
cargo test -p kitty-nvme --locked
cargo miri test -p kitty-nvme --locked
cargo build -p kitty-nvme --target x86_64-unknown-none --release --locked
```

### Controlador NVMe persistente e /disk

`--features nvme-disk-fs` conserva as filas e a função PCI desde a
inicialização até ao teardown. Seleciona o primeiro NVMe, namespace 1,
após virtio/AHCI, e fornece ReadSectors ao mount existente de GPT/FAT32
só de leitura em /disk, sobre uma raiz initrd já montada. Cada comando tem polling limitado e só mantém
o lock do dispositivo durante um setor. Há uma tentativa de instalação
por boot. Falhas de configuração libertam os recursos após disable e
quiescência PCI, ou conservam páginas em quarentena se isso falhar.

O mount atual usa LBAs GPT de 512 bytes, pelo que esta feature recusa
formatos nativos diferentes. A leitura isolada suporta também 1/2/4 KiB.
O BAR partilhado MSI-X continua a depender de #194; em QEMU recente,
`msix-exclusive-bar=on` permite a fixture sem contornar a proteção.

```sh
cargo xtask test-nvme-disk --release --bios
cargo xtask test-nvme-disk --release
```

O runner cria um initrd pequeno e discos GPT primário/de reserva.
Processos reais de Ring 3 abrem e leem KITTY.TXT, verificam limites,
EOF, direitos e caminhos. Dois leitores do kernel intercalam pedidos
antes do shutdown. O teste confirma seis páginas DMA devolvidas e handles
antigos com E_IO sem copiar dados após a revogação. Inclui rejeição de
formato nativo 4 KiB com limpeza de ambas as concessões e indisponibilidade
por BAR protegido, sem mount. Os quatro modos BIOS/UEFI debug/release
correm na CI; QEMU 8.2 apenas executa o caso protegido. Hardware físico
permanece pendente.

## Capacidades xHCI

`kitty-xhci` lê o cabeçalho de capacidades de um controlador xHCI 1.0 ou
posterior a partir de uma janela MMIO. Calcula os intervalos dos registos
operacionais, de runtime e de doorbell a partir das contagens anunciadas
de portas, grupos de registos de interrupção e slots. Recusa sobreposições e intervalos que
ultrapassem a janela concedida. Expõe ainda o tamanho dos contextos e o
suporte de endereços de 64 bits.

A leitura usa apenas o cabeçalho e pode correr antes de habilitar o
controlador. `take_ownership` segue a lista de capacidades estendidas,
com limites para o número de entradas e para o espaço MMIO. Se encontrar
a capacidade USB Legacy Support, pede a posse pelo byte do sistema
operativo e espera pela cedência. Só então desativa os SMIs e confirma
o estado por releitura.
Uma falha na transferência interrompe a inicialização.
[Especificação xHCI, secção 7.1](https://www.intel.com/content/dam/www/public/us/en/documents/technical-specifications/extensible-host-controler-interface-usb-xhci.pdf#page=519)

Após a transferência, o driver pode parar e reiniciar o controlador
com o bus mastering desativado.
`halt_and_reset` espera pelo fim da paragem e do reset, com um limite
de leituras em cada etapa. Em caso de erro a inicialização termina com
DMA desativado.

```sh
cargo test -p kitty-xhci --locked
cargo miri test -p kitty-xhci --locked
cargo build -p kitty-xhci --target x86_64-unknown-none --release --locked
```

O autoteste `selftest-xhci-pci` procura a classe PCI xHCI em QEMU.
Confirma a leitura do BAR0 do controlador NEC emulado e verifica
que o núcleo recusa esse BAR quando contém a tabela MSI-X. No ensaio
com acesso ao BAR, o reset limpa a configuração de slots após o teste
ativar um slot. Ambos os ensaios verificam que o bus mastering está
desativado. O NEC emulado permite verificar a lista de capacidades
estendidas sem suporte legado. Os testes no host simulam o firmware
a ceder a posse, a exceder o tempo limite e a manter os SMIs ativos.

### Filas de comandos e eventos

`CommandQueue` usa uma concessão DMA contígua abaixo de 4 GiB. A
primeira página contém as filas, a tabela de segmentos e o array de
apontadores para contextos de dispositivo. Quando o controlador anuncia
scratchpads, a concessão inclui páginas para o array de apontadores e
uma página por scratchpad. `command_queue_dma_bytes` calcula o tamanho
antes da alocação. Uma concessão insuficiente é recusada antes de
escrever nos registos do controlador. O alocador PCI atual limita uma
concessão a 64 páginas, o que permite até 62 scratchpads neste percurso.
Prepara os endereços após reset com o bus mastering desligado. Publica
o endereço da tabela de eventos depois de ativar o bus mastering, pois
o controlador pode ler a tabela enquanto está parado. O controlador
precisa de aceitar páginas de 4 KiB.

A fila aceita um comando de cada vez e verifica o tipo, o endereço e
o estado da conclusão. Além de No Op, atribui e liberta slots com
`Enable Slot` e `Disable Slot`. Usa o tipo de slot anunciado pelo
protocolo e mantém registo dos slots atribuídos. A falta de slots
é um resultado recuperável. Uma conclusão inesperada ou um tempo
limite obriga a parar a fila.

O autoteste executa 48 comandos No Op e verifica dois slots ativos e
a reutilização de um deles. Só devolve a concessão depois da paragem,
desativação do bus mastering, confirmação de ausência de transações
e reset. Os testes no host cobrem contagens não nulas e os apontadores
publicados. O controlador emulado usado no autoteste anuncia zero
scratchpads. A validação com scratchpads físicos continua pendente.

### Estado das portas

`scan_ports` lê o registo PORTSC de cada porta anunciada no cabeçalho.
Devolve a presença de um dispositivo, o estado de ativação da porta e o
identificador de velocidade quando disponível. O significado desse
identificador depende da capacidade de protocolo da porta. A leitura
preserva o estado da porta e os indicadores de mudança. O autoteste
verifica duas ligações em cinco portas com um teclado e um rato emulados.

`PortProtocols` lê as capacidades Supported Protocol, valida os
intervalos de portas e associa a cada uma a revisão e o tipo de slot.
Recusa intervalos sobrepostos, portas fora dos limites e entradas que
invadam a capacidade seguinte. A tabela de identificadores de velocidade
é validada quanto ao tamanho. O autoteste confirma três portas USB 2,
duas USB 3 e ambas as ligações em portas USB 2.

### Reset de portas USB 2

`reset_usb2_port` usa a fila de eventos com o controlador ativo.
Confirma o protocolo e o estado da ligação, limpa a notificação inicial
e uma conclusão antiga, e emite o reset. Aceita a conclusão quando
há um evento da mesma porta e o registo confirma a porta ativa, a
velocidade disponível e o fim do reset. As escritas preservam alimentação,
indicadores e opções de wake.

O chamador espera pela estabilização da ligação antes do pedido e
respeita o intervalo de recuperação antes de endereçar o dispositivo.
A fila guarda notificações de outras portas que ocorram durante o
reset ou enquanto aguarda um comando. [Especificação xHCI, secções 4.3.1 e 4.19.2](https://www.intel.com/content/dam/www/public/us/en/documents/technical-specifications/extensible-host-controler-interface-usb-xhci.pdf#page=321)

### Contexto de endereçamento USB 2

`write_usb2_address_context` prepara o Input Context de um dispositivo
ligado diretamente a uma porta raiz USB 2. Usa o tamanho de contexto
anunciado, o identificador de velocidade da porta e o endereço alinhado
do anel de controlo. `PortProtocols::usb2_speed` interpreta o identificador
pelas entradas PSI do protocolo ou pelos valores padrão quando não há
entradas. O endpoint 0 começa com pacotes de 8 bytes em baixa
e plena velocidade e 64 bytes em alta velocidade.

`address_usb2_device` associa o contexto de saída à DCBAA, submete
Address Device e verifica o estado e endereço publicados pelo controlador.
Retém até dois dispositivos. Cada um usa `ADDRESS_DMA_BYTES` adicionais e a
libertação de um slot permite reutilizar só a sua região.
`wait_reset_recovery` espera pelo menos 80 microframes
antes do comando. O autoteste endereça o teclado e o rato sucessivamente,
em BIOS e UEFI.

`device_descriptor_prefix` envia GET_DESCRIPTOR(Device) com oito bytes
de resposta através do endpoint zero. Publica os três estágios de
controlo e só aceita o evento do estágio final para o slot e endpoint
pedidos. Valida o tipo e comprimento do descritor e o tamanho de pacote.
O primeiro pedido é feito uma vez por dispositivo endereçado.
`device_descriptor` atualiza o tamanho de pacote com Evaluate Context
quando necessário e lê os 18 bytes do descritor. `configuration_descriptor`
lê o cabeçalho, verifica o comprimento anunciado e recebe o conjunto
completo, até 1024 bytes. Uma janela de receção curta deixa o endpoint
disponível para um novo pedido. Um resultado inválido exige teardown.

O anel de controlo reutiliza as entradas e alterna o ciclo após o Link
TRB. O teste QEMU repete seis vezes a leitura da configuração de cada
periférico e entrega os bytes a `kitty_usb_hid::Configuration` para
identificar teclado, rato e os endpoints interrupt IN.

`select_configuration` envia SET_CONFIGURATION com o valor validado no
descritor e `select_boot_protocol` envia SET_PROTOCOL para a interface
HID. Estes pedidos sem dados usam um estágio Status IN e verificam a
conclusão do respetivo TRB. O teste QEMU seleciona a configuração e o
protocolo boot do teclado e rato.
[Especificação xHCI 1.2, secção 4.3.4](https://cdrdv2-public.intel.com/625472/625472_xHCI_Rev1_2b.pdf#page=76)

### Relatórios por interrupt IN

`configure_interrupt_in` submete Configure Endpoint e verifica o estado
Running publicado pelo controlador. Usa um anel de 16 entradas, uma das
quais Link, e um buffer até 64 bytes dentro da concessão DMA existente.
Intervalos de baixa/plena velocidade convertem frames para o expoente de
microframes; alta velocidade usa bInterval − 1. Endpoints USB 3, hubs,
pacotes maiores e transações múltiplas continuam sem suporte.

`submit_interrupt_read` e `poll_interrupt_read` mantêm um pedido
pendente por dispositivo. NAK não é erro nem exige ressubmissão. Pacotes curtos devolvem
só os bytes recebidos; conclusões que não correspondam ao pedido tornam
a fila inutilizável até parar/resetar. Nenhum comando ou pedido de
controlo pode consumir o evento enquanto o relatório está pendente.
A memória só é recuperada após o teardown PCI existente.

Com a fixture xHCI descrita acima, `cargo xtask test-usb-hid --release`
(acrescentar `--bios` para BIOS) injeta 16 pressões e libertações de A e
seis sequências de movimento e botão do rato pelo monitor QEMU.
A feature `selftest-usb-hid` descodifica e valida os 50 relatórios no kernel,
atravessa os limites dos anéis e verifica a libertação de DMA. O teste
corre em BIOS e UEFI na CI release. O serviço permanente e o
ensaio em hardware físico continuam pendentes.

### Entrega USB HID a INPUT

`KeyboardInput` traduz os usages para os mesmos `KeyCode` de INPUT, definidos
no crate interno `kitty-ps2`. Modificadores são entregues antes das teclas,
libertações antes de novas pressões. Usages ANSI/ISO que representam a mesma
posição não provocam libertações falsas ou pressões duplicadas. O adaptador
não cria repetições; o serviço terá de implementar a repetição por temporizador.

`devices::usb_hid` (`usb-hid-input`) mantém o layout PT-PT por teclado, envia
teclas e texto com `input::push_key`, e movimento/botões com `input::push`.
Na desconexão liberta teclas e botões e limpa o estado do layout. Não escreve
diretamente na consola. Y é alargado antes da inversão de sinal, incluindo -128.

O ensaio QEMU passa os 50 relatórios pela integração, incluindo uma tecla morta
seguida de E (`é`) e a cedilha (`ç`). Um grant INPUT temporário modela um leitor
ativo; verifica eventos pendentes, ausência de perdas, consola isolada e limpeza
quando o grant é largado. Não substitui o ensaio de leitura dos eventos USB em
Ring 3 nem o serviço permanente. O transporte retém agora dois dispositivos e permite um pedido pendente
por dispositivo. O serviço permanente continua pendente.

### Dois dispositivos no mesmo xHCI

A fila mantém estado de enumeração, contexto, anéis e dados separados para
dois slots. A concessão mínima é `command_queue_dma_bytes + 2 * ADDRESS_DMA_BYTES`
quando ambos forem usados. A capacidade esgotada e uma região DMA incompleta
são recusadas antes de alterar o estado dos dispositivos existentes.

Cada slot pode ter um pedido interrupt pendente, mas comandos e controlo
continuam a exigir que todos os relatórios tenham terminado. O chamador deve
percorrer os slots pendentes: um evento válido de outro slot fica no anel e
faz `poll_interrupt_read` devolver `None`. Um evento que aponta para a região
errada é sempre recusado. Disable Slot limpa apenas o estado desse dispositivo.

O QEMU retém teclado e rato ao mesmo tempo, enumera ambos antes dos relatórios
e mantém o pedido do rato pendente durante as 32 transferências do teclado.
Os testes host/Miri alternam a ordem de conclusão durante 100 relatórios,
com eventos e ciclos independentes, e verificam a recusa de DMA insuficiente.

### Posse dos registos pela fila xHCI

`OwnedCommandQueue<R, M>` conserva registos e DMA no próprio valor, sem
referências para campos temporários. O controlador pode assim mover a fila
para o serviço permanente. `prepare_owned` devolve ambos os recursos em erro;
`registers` permite parar/resetar e `into_parts` recupera ambos depois de
quiescência PCI. O chamador continua responsável pelo teardown do dispositivo
antes de libertar a memória. Não há unsafe nem conversão de lifetimes.

A API `CommandQueue` mantém a forma emprestada existente. O HAL delega
`RegisterBlock` para referências, preservando larguras e limites, incluindo
traits dinâmicos. Os testes cobrem o retorno e o ciclo de vida dos recursos,
a ausência de escritas num erro inicial e os limites das referências.
O QEMU usa a forma com posse para enumerar ambos os dispositivos, receber
os relatórios e recuperar registos e DMA no teardown, em BIOS e UEFI.
