# Roadmap

Estados: **TODO** · **EM CURSO** · **FEITO**. Dono: **CLAUDE** ou **CODEX**.
Cada um atualiza só as suas tarefas (no mesmo PR em que as faz).
As tarefas marcadas **GUI-PREP** existem para que o núcleo já nasça
preparado para a interface gráfica (Fases 10–14). As tarefas marcadas
**CAPS** fazem com que as syscalls e o IPC usem handles de capacidades
desde o início, para a Fase 15 não obrigar a refazê-los (D-058).

**Processo contínuo:** a partir da Fase 6, cada fase concluída acaba com uma
ronda de red team vs blue team (`docs/REDTEAM.md`).

## Fase 0 — Organização do projeto
| Tarefa | Dono | Estado |
|---|---|---|
| Estrutura do workspace, toolchain, perfis de compilação | CLAUDE | FEITO |
| Ficheiros de coordenação (CLAUDE.md, AGENTS.md, docs/…) | CLAUDE | FEITO |
| `cargo xtask` (build, esp, iso, run, test) | CLAUDE | FEITO |
| CI inicial (fmt, clippy, arranque UEFI/BIOS/release) | CLAUDE → CODEX | FEITO (dono passa a CODEX) |
| Etiquetas `para-claude` / `para-codex` no GitHub | CLAUDE | FEITO |
| Subagentes do Claude Code (`security-reviewer`, `test-writer`, `explorer`) | CLAUDE | FEITO |

## Fase 1 — Arranque e output
| Tarefa | Dono | Estado |
|---|---|---|
| Arranque via Limine (BIOS + UEFI), W^X por segmento | CLAUDE | FEITO |
| Porta série inicial (COM1, polling) | CLAUDE | FEITO |
| Consola de texto no framebuffer | CLAUDE | FEITO |
| Panic handler com localização | CLAUDE | FEITO |
| Teste de arranque no QEMU (isa-debug-exit) | CLAUDE → CODEX | FEITO (mínimo) |
| Recuperação de falhas transitórias ao descarregar o Limine | CODEX | FEITO (#56), com teste automático das tentativas |
| Instalação do QEMU na CI a partir das fontes Ubuntu | CODEX | FEITO (#67). A matriz de arranque usa o instalador da CI |
| Captura e comparação visual do texto de arranque no framebuffer | CODEX | FEITO (#82). Comparação da captura com a referência em BIOS e UEFI |
| Benchmark de arranque no QEMU | CODEX | FEITO (#82). A CI compara a mediana em BIOS/release com a base do PR |
| Teste de integração de panic no QEMU (código de saída e série) | CODEX | FEITO (CI da Fase 2) |

## Fase 2 — CPU: GDT, TSS, IDT, exceções
| Tarefa | Dono | Estado |
|---|---|---|
| GDT própria + TSS com pilhas IST (double fault, NMI, machine check) | CLAUDE | FEITO |
| IDT + handlers de exceções com relatório útil (registos, código de erro) | CLAUDE | FEITO |
| Autotestes no kernel (`selftest-page-fault`, `selftest-double-fault`) + `xtask --features/--expect-panic` | CLAUDE | FEITO |
| Testes no QEMU: #BP, #PF e #DF com verificação do relatório (UEFI/BIOS, debug/release) | CODEX | FEITO |

## Fase 3 — Memória
| Tarefa | Dono | Estado |
|---|---|---|
| PMM (base de dados de frames + lista livre fora de banda, a partir do memory map do Limine) | CLAUDE | FEITO |
| Paginação própria (tabelas de 4 níveis), mapear kernel e HHDM | CLAUDE | FEITO |
| Heap do kernel (`#[global_allocator]`): classes de tamanho + páginas com guarda | CLAUDE | FEITO |
| SEGURANÇA: NX (EFER.NXE), W^X em todo o kernel, CR0.WP | CLAUDE | FEITO |
| SEGURANÇA: GDT/IDT só de leitura, alias do kernel no HHDM só de leitura, auditoria W^X no arranque | CLAUDE | FEITO |
| SEGURANÇA: páginas de guarda em todas as pilhas | CLAUDE | FEITO |
| SEGURANÇA: frames libertados limpos a zero | CLAUDE | FEITO |
| Registo dinâmico de consolas (`console::register`) | CLAUDE | FEITO |
| `xtask test --expect <texto>` e autotestes de falhas de memória | CLAUDE | FEITO |
| GUI-PREP: PMM com contagem de referências por frame (frames partilhados entre espaços de endereçamento; limpo a zero só quando a última referência sai) | CLAUDE | FEITO |
| GUI-PREP: tipos de cache no VMM via PAT (WB, WC, UC) — `map_mmio(…, CacheType::WriteCombining)` | CLAUDE | FEITO |
| Testes QEMU do PMM, heap, W^X, NX, WP, páginas de guarda, IDT e MMIO | CODEX | FEITO |
| Testes e fuzzing do allocator no host | CODEX | FEITO (#125). Fuzzing das classes e do número de páginas no host, gestão do heap testada em QEMU |

## Fase 4 — Interrupções de hardware
| Tarefa | Dono | Estado |
|---|---|---|
| Spinlocks que desativam interrupções (`IrqSpinLock`); todos os locks globais convertidos | CLAUDE | FEITO |
| API de registo de handlers de IRQ (`irq::register_isa`, EOI pelo núcleo, trait `InterruptController`) | CLAUDE | FEITO |
| PIC 8259 como controlador de arranque (remapeado, tudo mascarado) | CLAUDE | FEITO |
| `kitty-hal` + portas legadas reclamáveis (i8042, PIT, CMOS) + `devices::init` | CLAUDE | FEITO |
| Descoberta ACPI (RSDP → MADT validada e copiada) + capacidades APIC filtradas (#18) | CLAUDE | FEITO |
| Descodificador MADT para endereços APIC, overrides ISA e rotas NMI locais | CODEX | FEITO (#20 e #82). Fuzzing dos pares de rotas ISA na CI |
| Capacidades para drivers: configuração PCI só de leitura (#70) e COM2 + IRQ 3 (#72) | CLAUDE | FEITO |
| Driver do Local APIC + IO APIC | CODEX | FEITO (#82). I/O APIC validado e fallback para o PIC testado com MADT ausente, em BIOS e UEFI |
| Driver do timer (APIC timer / HPET) → chama `sched::tick()` | CODEX | FEITO (#82). LAPIC calibrado pelo PIT, ligado a `sched::tick()` e validado em QEMU com fallback e reconhecimento de interrupções |
| Driver do teclado PS/2 | CODEX | FEITO (#82 e #114). Teclado pelo IRQ1, com cobertura de PIC e I/O APIC |
| Driver UART completo (interrupções, input) | CODEX | FEITO (#59, #78, #92, #121). Receção COM2 pelo IRQ 3 validada com PIC e I/O APIC. COM1 reservada ao diagnóstico |
| Driver legado PIT periódico (IRQ0) | CODEX | FEITO (#19 e #48). PIT a 100 Hz ligado a `sched::tick()` |
| Descodificador Set 2 do teclado PS/2, testes no host e Miri | CODEX | FEITO |
| Transporte i8042 (configuração Set 2 e leitura de bytes) | CODEX | FEITO |
| Integração do teclado PS/2 no kernel e testes de IRQ1 em QEMU | CODEX | FEITO |

## Fase 5 — Scheduler
| Tarefa | Dono | Estado |
|---|---|---|
| Threads do kernel + troca de contexto mínima em assembly | CLAUDE | FEITO |
| Scheduler preemptivo round-robin | CLAUDE | FEITO |
| Prioridades no scheduler | CLAUDE | FEITO (#124). Quotas de um tick (`Normal`) ou dois (`High`) na mesma fila FIFO |
| DESEMPENHO: medir a troca de contexto em ciclos (rdtsc) | CLAUDE | FEITO (autoteste no arranque) |
| SEGURANÇA: pilhas de thread com página de guarda, limpas ao libertar; sem preempção com spinlock preso | CLAUDE | FEITO |
| GUI-PREP: filas de espera (bloquear/acordar threads) — base do IPC e dos eventos de input | CLAUDE | FEITO |
| Benchmark de `yield` cooperativo e troca de contexto | CODEX | FEITO (#82). `cargo xtask bench-scheduler` e resultados em [BENCHMARKS.md](BENCHMARKS.md) |
| Testes QEMU de preempção, espera e guarda das pilhas de threads | CODEX | FEITO (#42 e #82). Arranque, espera, preempção e guardas verificados em BIOS e UEFI |

## Fase 6 — User mode
| Tarefa | Dono | Estado |
|---|---|---|
| `syscall` (saída por `iretq`), tabela de syscalls, validação de TODOS os argumentos (6c) | CLAUDE | FEITO |
| `UserPtr<T>`, `copy_from_user` / `copy_to_user` (com recuperação de #PF) | CLAUDE | FEITO |
| Espaços de endereçamento separados por processo; entrada em ring 3, `TSS.RSP0`, `swapgs`, exceções de user matam o processo, FPU/SSE por thread (6b) | CLAUDE | FEITO |
| ELF loader (validação completa, cópia para frames novos) e arranque de `/sbin/init` (6d) | CLAUDE | FEITO |
| GUI-PREP/CAPS: objetos do kernel + tabela de handles por processo, com direitos e geração (D-018, D-051, D-063) | CLAUDE | FEITO (objeto CONSOLE; os outros chegam com as suas fases) |
| CAPS: ABI "capability-first": toda a syscall com efeito fora do próprio processo recebe um handle; sem nomes nem caminhos globais; bits de direitos 16–31 reservados por tipo de objeto; `E_BADSIG` reservado (D-058) | CLAUDE | FEITO para as syscalls atuais (#101, #102, #114 e #115) |
| CAPS: `process_spawn(imagem, grants)` com `SPAWN_COPY`/`SPAWN_MOVE`, tudo ou nada (#79, D-064) | CLAUDE | FEITO |
| PREP-15: campos `uid`/`gid` no processo e pontos de auditoria nas syscalls sensíveis (sem efeito até à Fase 15) | CLAUDE | `uid` e `gid` a zero desde a Fase 6b (#91). Ligação dos pontos ao registo de auditoria pendente com a Fase 15 |
| SEGURANÇA: SMEP, SMAP, UMIP ativos | CLAUDE | FEITO |
| Biblioteca de syscalls para userland | CODEX | FEITO (#122). `kitty-syscall` expõe a ABI 0–13 e a shell usa-a em Ring 3. Testado em BIOS e UEFI, debug e release |
| Benchmark de ciclos por syscall | CODEX | FEITO (#123). `cargo xtask bench-syscall` em BIOS e UEFI. A CI guarda o relatório BIOS/release |
| Fuzzing das syscalls | CODEX | Fuzzing dos validadores de intervalos e grants no host (#127). Despacho e direitos verificados pelos autotestes em Ring 3 |
| Ronda 1 de red team vs blue team (`docs/REDTEAM.md`) | CLAUDE + CODEX | Validação defensiva das Fases 6–9 registada (#196 e #217). As posições da tabela são retiradas quando a geração se esgota, com regressão no autoteste de arranque (#216). |

## Fase 7 — Sistema de ficheiros e shell
| Tarefa | Dono | Estado |
|---|---|---|
| VFS | CODEX | FEITO (#83, #96 e #100). Raiz só de leitura montada no arranque e pesquisa relativa por handle de diretório |
| initrd (módulo do Limine) | CODEX | FEITO (#83 e #100). Parser USTAR, empacotamento, montagem e leitura verificados em BIOS e UEFI |
| Shell em userland | CODEX | FEITO (#100). Shell em Ring 3, teclado e leitura do initrd verificados em QEMU |
| Entrega do módulo initrd ao VFS (`Platform::initrd`, validado, só de leitura) (#22) | CLAUDE | FEITO |
| Syscalls de ficheiros no núcleo: `open_at(dir_handle, caminho, direitos)`, `file_read` (raiz só de leitura do initrd; escrita quando houver FS de disco) (D-064) | CLAUDE | FEITO (só leitura) |

## Fase 8 — Aleatoriedade e permissões
| Tarefa | Dono | Estado |
|---|---|---|
| Gerador de números aleatórios do kernel (RDRAND/RDSEED + entropia, ChaCha20 com fast key erasure, `random_fill`) (8a, D-066) | CLAUDE | FEITO |
| Teste de arranque sem RDSEED nem RDRAND | CODEX | A CI verifica o aviso de entropia fraca, `random_fill` em Ring 3, ASLR e KASLR em BIOS e UEFI release |
| KASLR: kernel PIE (só relocações `RELATIVE`) deslocado pelo Limine (`kaslr: yes`) dentro dos 2 GiB de cima (8c, D-068) | CLAUDE | FEITO |
| ASLR em user space: pilha aleatória (16 + 8 bits) e PIE estáticos numa base aleatória (24 bits) (8b, D-067) | CLAUDE | FEITO |
| Validação do layout ELF do núcleo | CODEX | FEITO (#103). CI verifica a imagem PIE, as permissões dos segmentos e o ponto de entrada |
| Modelo de capacidades/permissões por processo | CLAUDE | MOVIDA (base na Fase 6, D-058; utilizadores e permissões na Fase 15) |

## Fase 9 — Escala
| Tarefa | Dono | Estado |
|---|---|---|
| SMP (vários núcleos), locks por CPU | CLAUDE | FEITO (9a–9c): APs arrancados com as mesmas proteções (D-069), IPIs e TLB shootdown (D-070), scheduler em todos os CPUs com run queue partilhada (D-071). Depois: IRQs de dispositivos nos APs (TPR/I/O APIC) e filas por CPU se for medido |
| Cobertura de arranque SMP em QEMU | CODEX | FEITO (#119). A CI verifica 1 e 4 CPUs, a recusa de um CPU e o limite de 16 de 20 CPUs. |
| Descoberta de processadores xAPIC na MADT | CODEX | FEITO (#111). A CI verifica a contagem anunciada, a recusa de um CPU e o arranque sem MADT em BIOS e UEFI. |
| Descoberta de dispositivos PCI | CODEX | Enumeração só de leitura (#110, #92), incluindo o barramento principal e uma placa atrás de uma ponte no QEMU. Validação em hardware real pendente |
| Sistema de ficheiros em disco | CODEX | Leitura FAT32 e GPT integradas (#84 e #85). Adaptador de sectores integrado (#112). O ensaio QEMU lê um ficheiro fragmentado através de virtio-blk → sectores → GPT → FAT32, incluindo a GPT de reserva. Interface comum FileSystem para initrd e FAT32 integrada (#147). Vista GPT com posse do leitor integrada (#151). Ficheiros FAT32 com montagem partilhada no #152. Montagem opcional e permanente em /disk integrada (#153), só de leitura, com handles de processos e ensaios em Ring 3. O #172 limita o custo das procuras com checkpoints da FAT. Escrita, múltiplos discos e hardware real pendentes |
| Descoberta x2APIC na MADT | CODEX | Parser integrado (#130) para registos tipo 9 com IDs e UIDs de 32 bits. Interrupções e arranque em modo x2APIC pendentes. |
| Posse de funções PCI, BAR, DMA e bus mastering para drivers (D-072) | CLAUDE | FEITO (9d-1 posse e BAR; 9d-2 buffers de DMA e bus mastering, verificado com um IDENTIFY AHCI por DMA no QEMU; 9d-3a MSI de um vetor, verificado com a interrupção de fim do IDENTIFY; 9d-3b MSI-X com a tabela só do núcleo, verificado com uma leitura virtio-blk). Depois: INTx se for preciso |
| Controlador virtio-blk | CODEX | Descoberta PCI, validação de registos e cálculo da fila dividida integrados (#113). A CI distingue os modos moderno e legado. A posse, os BAR e a DMA estão disponíveis (#137 e #138). Acesso MMIO (#144) e negociação de VERSION_1 e RO (#145) integrados. Fila DMA e leituras de sectores de 512 bytes integradas (#146), com polling e teardown após reset. Ligação ao leitor GPT/FAT32 integrada (#112). Fila com posse DMA integrada (#148). Controlador persistente integrado (#150), incluindo dois leitores e shutdown; mount só de leitura no VFS integrado (#153). |
| Mais drivers (AHCI/NVMe, rede) | CODEX | AHCI: geometria ATA/FIS (#155) e fila DMA (#156) integradas, com leituras de sectores, limites, timeout/estado de falha, teardown e percurso GPT/FAT32, incluindo GPT de reserva. Descoberta de controlador PCI e porta SATA verificada no autoteste com um segundo controlador no QEMU. Backend AHCI retido verificado com montagem e handles em Ring 3 em BIOS e UEFI. Ativação opt-in com `ahci-disk-fs`. Validação física AHCI, NVMe e rede pendentes |
| Cobertura de IPIs, invalidação do TLB e pânico de um AP em QEMU | CODEX | #131 incorporado no ramo do #120. Verifica um CPU e quatro CPUs, incluindo a recusa de um AP e o relatório de pânico. |
| Cobertura do scheduler SMP em QEMU | CODEX | O #134, sobre o #132, verifica preempção e Ring 3, incluindo arranque sem timer periódico, recusa de um AP e limite de CPUs. O #132 corrigiu a falha em BIOS debug. O #134 conserva o diagnóstico de expiração e os testes adicionais. |
| Geometria de namespaces e registos NVMe | CODEX | Descodificação Identify e validação do formato LBA incluídas (#218). O driver valida CAP e dimensiona a janela dos doorbells. Mapeamento PCI (#194), filas e leitura de setores pendentes. |

## Fase 10 — Gráficos base
| Tarefa | Dono | Estado |
|---|---|---|
| Biblioteca gráfica em user space: píxeis, retângulos, linhas, blit | CODEX | FEITO. Primitivas BGRA8888 integradas em `main` com o #64. |
| Fontes bitmap, depois PSF e TrueType simples | CODEX | Fonte bitmap, leitor PSF2 e fuzzing da geometria integrados com o #64 (inclui #54 e #66). TrueType: tabelas, índice Unicode e limites dos glifos implementados. Glifos simples e compostos por coordenadas desenhados em BGRA, com métricas horizontais. PSF2 Unicode ligado ao renderer da cena com cache de índices e nomes completos; TrueType na interface, recursos reais e integração nativa pendentes. |
| Double buffering | CODEX | FEITO. Dois buffers com apresentação total ou parcial integrados com o #64. |
| Framebuffer mapeado com write-combining (usa a API de PAT da Fase 3) | CODEX | FEITO (#135 e #136). A CI verifica as páginas ativas e o PAT em QEMU. Mapeamento em user space e revogação por `DISPLAY` integrados. Ensaio em hardware físico pendente. |
| Ecrã de arranque: lease do framebuffer, `time::monotonic_ms`, progresso do arranque e thread de splash (#87) | CLAUDE | FEITO |
| Contrato do objeto `DISPLAY` em INTERFACES.md (#74) | CLAUDE | FEITO (implementação depois da 6c) |
| Objeto `DISPLAY`: `display_map(h, out)` com `MAP` e revogação da lease (D-058, #74) | CLAUDE | FEITO (#136). Dois quadros e devolução à consola por fecho e por saída verificados em Ring 3 no QEMU. Integração com o compositor de produção pendente. |
| Identidade "kitty": ecrã de arranque com o logótipo do gato e uma animação simples | CODEX | FEITO (#88 e #93). Animação opcional de seis segundos, com o gato a piscar e uma barra de progresso |
| Identidade "kitty": arte e animação de arranque do Pantufa (crate `kitty-pantufa`, D-157) | CLAUDE | FEITO (#89, #93). Arte de arranque ligada ao framebuffer |
| Identidade "kitty": arte das restantes cenas (sala do wallpaper, desligar, kernel panic, poses e cabeça) em `kitty-pantufa` | CLAUDE | Arte e testes do crate integrados (#97). Ligação das cenas ao sistema pendente |
| Identidade "kitty": mostrar o ecrã de arranque no framebuffer com `kitty-pantufa` (fases reais, sem espera no arranque) | CODEX | Ligado à lease do #94 (#90, #93). Cedência de CPU corrigida (#149) quando o desenho ultrapassa o prazo da frame; regressão de intervalo zero no QEMU. Entrega ao login pendente da interface gráfica |

## Fase 11 — Input
| Tarefa | Dono | Estado |
|---|---|---|
| Driver de rato PS/2 | CODEX | FEITO (#100). IRQ12 e fila partilhada com o teclado no `main`. A CI verifica movimento, clique e libertação em QEMU. |
| Layout ISO PT-PT para a consola | CODEX | FEITO (#100). A shell em Ring 3 recebe UTF-8 e controlos. A CI verifica acentos, edição, cedilha e AltGr em QEMU. |
| Driver USB HID (teclado e rato) | CODEX | Descodificação dos relatórios boot e seleção de interfaces e endpoints em Rust seguro (D-158). Enumeração e receção de relatórios por interrupt IN verificadas em QEMU BIOS/UEFI. Conversão para códigos físicos e layout PT-PT, entrega à fila INPUT e isolamento da consola verificados em QEMU. Faltam o serviço permanente, leitura USB em Ring 3, repetição por temporizador e validação física. |
| Sistema de eventos de input unificado (`InputEvent`: teclado + rato) | CODEX | Teclado e rato ligados a `INPUT` no #100, sobre o #114. Entrega em Ring 3 verificada em QEMU. Timestamps dependem do relógio monotónico |
| Entrega dos eventos ao user space só a quem tem o handle do objeto `INPUT`, dado pelo `init` (sem `input_open` por nome; D-019, D-058); fila de 256 com marcador de perda, esvaziada na troca de dono, `input_read` (6e) | CLAUDE | FEITO (D-065) |
| Descoberta e inicialização do controlador USB xHCI | CODEX | Capacidades, posse do firmware, reset do controlador e das portas USB 2, filas DMA, protocolos e slots incluídos (#205 a #215). BIOS/UEFI em QEMU confirmam o reset de duas portas e a reutilização de filas e slots. Scratchpads e os contextos de entrada para endereçamento USB 2 têm testes no host. Address Device verificado com teclado e rato USB 2 em QEMU BIOS/UEFI. Descritores completos de dispositivo e configuração HID lidos em QEMU, incluindo a atualização do tamanho do endpoint zero e reutilização do anel. Seleção da configuração e protocolo HID boot verificados em QEMU. Configure Endpoint e 50 relatórios interrupt HID verificados em QEMU BIOS/UEFI, com reutilização dos anéis e teardown DMA. Integração dos relatórios com INPUT verificada no autoteste. Dois dispositivos retidos e pedidos interrupt simultâneos verificados no QEMU; conclusões em ordem alternada cobertas no host/Miri. Fila com posse dos registos e DMA, sem referências temporárias, validada em QEMU. Serviço permanente, Ring 3 USB e validação física pendentes. |

## Fase 12 — Memória partilhada e IPC rápido
| Tarefa | Dono | Estado |
|---|---|---|
| Syscalls de buffers partilhados: criar, mapear, partilhar por handle, com direitos (READ/WRITE/MAP/TRANSFER) | CLAUDE | FEITO (12a, D-074, #159): `mem_create`, `mem_map`, `mem_unmap`, `mem_size`; handle só de leitura dá páginas só de leitura. Ring 3 com dois processos verificado localmente em BIOS/UEFI debug/release, 1/4 CPUs; reserva física atómica na integração (#160). Na Fase 15, a quota por utilizador tem de contar também os objetos mantidos vivos só por mapeamentos |
| Chamadas de memória partilhada em `kitty-syscall` | CODEX | Implementadas em `kitty-syscall` (#169). |
| Canais de mensagens (mensagens pequenas copiadas + transferência de handles: o handle sai do emissor, exige `TRANSFER`, e os direitos só podem diminuir; D-058) | CLAUDE | FEITO (12b, D-075): `channel_create`, `channel_send`, `channel_recv`; verificado em Ring 3 com receptor bloqueado, transferência de um MEMORY e kill |
| DESEMPENHO: medir a latência de ida e volta de uma mensagem em ciclos | CLAUDE | FEITO (12c): medida em Ring 3 em cada arranque (`[ipc] latency`). Base no QEMU TCG, release: ~35 000 ciclos por send + recv no mesmo processo (≈ 5 syscalls nulas) e ~580 000 por ida e volta entre dois processos (≈ 80 syscalls nulas). O TCG não representa o hardware; otimizar só com medições em KVM ou hardware real |
| Fuzzing das syscalls de memória partilhada e canais | CODEX | 256 casos reproduzíveis em Ring 3, com fila cheia, mensagens em ambos os sentidos, transferência de MEMORY e limites da receção. A CI corre em BIOS e UEFI release. |
| Chamadas de canais em `kitty-syscall` | CODEX | Criação, envio com transferência e receção implementados. Verificados num executável Rust em Ring 3, em BIOS e UEFI |

## Fase 13 — Compositor / gestor de janelas (user space)
| Tarefa | Dono | Estado |
|---|---|---|
| Codificação e descodificação de mensagens D-077 | CODEX | Controlo, pedidos, respostas e eventos ligados ao dispatcher, com testes e fuzzing. Adaptador nativo/compositor executável pendentes |
| Gestão dos buffers e apresentação das janelas D-077 | CODEX | Dois slots, limite por cliente e dano ligados ao dispatcher. present_with consome só submissões selecionadas após confirmação do callback confiável, com RELEASE/FRAME_DONE e rollback em erro. Host/Miri/fuzzing; renderer e MEMORY/DISPLAY nativos pendentes |
| Posicionamento e dimensão real das janelas D-077 | CODEX | Geometria com barra reservada, decoração e dimensão de MEMORY usada no CREATE/WINDOW do dispatcher. Integração visual nativa pendente |
| Envio de eventos D-077 | CODEX | Fila por cliente, fusão de movimentos, contrapressão e envio não bloqueante ligados no dispatcher. Backend nativo pendente |
| Sessão de cliente e identificadores de janela D-077 | CODEX | HELLO, tabela de quatro janelas com geração e buffers ligados no dispatcher; admissão confiável por admit. Adaptador do canal de controlo do init pendente |
| Protocolo compositor ↔ aplicações (mensagens, buffers, eventos) em `docs/INTERFACES.md` | CLAUDE | FEITO (especificação, D-077): ligações pelo `init` com nome confiável, mensagens de tamanho exato, buffers MEMORY sem `WRITE` para o compositor, double buffering com `RELEASE`/`FRAME_DONE`, compositor que nunca bloqueia. Implementação: Codex |
| Foco, encaminhamento do input e "secure attention key" (combinação de teclas que só o compositor vê) | CLAUDE | Regras especificadas (D-077): foco só por ação do utilizador, rato pelo retângulo com captura durante o clique, Ctrl+Alt+Del nunca entregue, barra de topo confiável. A implementar no compositor (Codex); revisão minha na "Revisão de segurança do compositor" |
| Composição das janelas, cursor, cliques | CODEX | Renderer compõe alfa, nomes/decor/barra e cursor original. SAK desenha seletor opaco com rato, lista geracional congelada, páginas e Voltar; controlos só após apresentação confirmada, sem ler/adotar pixels de aplicações. needs_presentation evita ciclo por buffers ocultos. Teclado/refresh/fecho na UI, fontes reais, ciclo e INPUT/DISPLAY nativos pendentes |
| Redesenhar só as zonas alteradas (dirty rectangles) | CODEX | Damage e renderer recompõem regiões e devolvem as regiões efetivas da apresentação; cache nova/inválida pede cópia completa. Host/Miri/fuzzing; cópia DISPLAY nativa pendente |
| Kernel para o compositor: esperar em vários objetos, `clock_now` e 128 mapeamentos de MEMORY por processo | CLAUDE | FEITO (D-078): `object_wait` (CHANNEL e INPUT, máscara, timeout, kill) e `clock_now`, verificados em Ring 3 em cada arranque. Quotas por processo na Fase 15 |
| Relógio e espera em `kitty-syscall` | CODEX | Wrappers de `clock_now` e `object_wait` implementados. Máscara de 32 objetos, polling e timeout verificados em Ring 3, em BIOS e UEFI |
| Filtragem do teclado e atalhos reservados D-077 | CODEX | KeyboardFocus implementado em kitty-gfx, com isolamento de teclas/modificadores por foco, Alt+Tab, Ctrl+Alt+Del, bloqueio durante UI confiável e quarentena após perda. Testes host/Miri e fuzzing; ligação ao INPUT/transporte e compositor executável pendentes |
| Captura do rato e proteção contra cliques D-077 | CODEX | PointerRouter implementado com cena confiável de até 96 janelas, hit-test retangular, guarda de 500 ms, primeiro clique só para foco, captura muda e captura da aplicação/controles confiáveis. Testes host/Miri, fuzzing e coerência com WindowStack de 96 janelas; ligação ao INPUT/transporte e política completa da cena pendentes |
| Dono da cena e política de foco D-077 | CODEX | WindowScene implementado com 24 clientes/96 janelas, identidades sem reutilização, foco por cliente, fallback restrito, empilhamento, dano e exposição. Liga filtros de teclado/rato, SAK/Alt+Tab e fronteiras de timestamps contra eventos enfileirados antigos; host/Miri/fuzzing. Layout, adaptadores nativos e compositor executável pendentes |
| Dispatcher e posse de recursos D-077 | CODEX | WindowServer em kitty-compositor liga sessões, cena, buffers MEMORY com direitos/tamanho reais e canais não bloqueantes. 24 clientes, orçamento por ronda, contrapressão, rollback/Drop e clock final de foco; host/Miri/fuzzing. present_with confirma submissões selecionadas após sucesso do callback e conserva as restantes. Adaptadores nativos, allocator, layout (#257), renderer/DISPLAY e executável Ring 3 pendentes |
| Visibilidade e fronteira de input após apresentação D-077 | CODEX | Geometrias pendentes bloqueiam hover/cliques; os 500 ms começam no Ok de apresentação com clock final. Foco/UI/perda bloqueiam KEY/gestos até ao quadro, mantendo SAK. Fundo não engole teclas alheias, guardas inalteradas não reiniciam e erro não confirma visibilidade. Host/Miri/fuzzing da cena/router/servidor; validação DISPLAY/INPUT nativos pendente |
| Renderer de pixels e nomes confiáveis D-077 | CODEX | SceneRenderer com PSF2/cache de índices, leitura de pixels por cópia privada de 512 B, alfa, nomes completos e títulos recortados, barra protegida, dano efetivo e recuperação da cache. Host/Miri/fuzzing; UI ativa devolve erro até existir renderer confiável, e adaptadores/fontes/cursor/execução nativa pendentes |
| Revisão de segurança do compositor (isolamento entre janelas, ver SECURITY.md) | CLAUDE | TODO |

## Fase 14 — Toolkit e aplicações
| Tarefa | Dono | Estado |
|---|---|---|
| Toolkit: botões, caixas de texto, menus | CODEX | TODO |
| Terminal gráfico | CODEX | Composição da grelha PSF2 numa janela verificada em memória e demonstração no host com validação dos glifos usados em revisão (#64). Ligação à consola e apresentação pendentes |
| Explorador de ficheiros | CODEX | TODO |
| Ambiente de trabalho com barra de tarefas e tema "kitty" | CODEX | TODO |
| Identidade "kitty": tema de cores, ícones e cursor próprios; mascote no ambiente de trabalho; comando `meow` e outros easter eggs | CODEX | Planeamento em `docs/IDENTITY.md`. Implementação pendente |
| Jogos feitos de raiz: snake e tetris (servem também para testar gráficos, input e desempenho) | CODEX | Ensaios de input, gráficos e temporizador planeados em `docs/IDENTITY.md` |

> **Gráficos da identidade "kitty":** todos originais, criados por nós
> (logótipo, ícones, cursor, mascote, jogos). Nada de imagens, fontes ou
> sons com direitos de autor.

## Fase 15 — Utilizadores, permissões e sandbox
| Tarefa | Dono | Estado |
|---|---|---|
| Multiutilizador no kernel: UIDs/GIDs, permissões em ficheiros e processos (decidem que handles uma sessão recebe; D-055) | CLAUDE | TODO |
| Modelo de capacidades completo: cada processo só tem os handles que lhe foram dados (ficheiros, rede, ecrã, áudio); por defeito não tem nenhum | CLAUDE | TODO |
| Registo de auditoria no kernel: abrir ficheiros protegidos, pedir rede, mudar permissões, falhas de autenticação; buffer protegido, lido só por quem tem o handle `AUDIT` (a conta de administrador) | CLAUDE | BASE FEITA (D-080): anel de 256 registos, handle AUDIT para o `init`, `audit_read` (syscall 23); eventos de capacidade recusada, quota, spawn e falha. Faltam os eventos de ficheiros protegidos, rede, permissões e autenticação, que chegam com essas funcionalidades |
| Quotas por grupo de processos: MEMORY (16 MiB), canais (64) e processos (32), cobradas a quem cria até o objeto morrer; cada aplicação lançada pelo `init` tem o seu grupo, os filhos partilham o do pai; todas as aplicações juntas deixam uma reserva ao `init` | CLAUDE | FEITO (D-079): `security/quota.rs`, autoteste `[quota]` em cada arranque. Por utilizador quando houver UIDs |
| Ecrã de login gráfico, gestão de contas, aplicação para ver o registo de auditoria | CODEX | TODO |
| O compositor e o VFS respeitam as capacidades (uma app sem a capacidade "ecrã" não abre janelas) | CODEX | TODO |

## Fase 16 — Criptografia, arranque verificado e disco encriptado
| Tarefa | Dono | Estado |
|---|---|---|
| Biblioteca de criptografia própria (crate `kitty-crypto`, educativa e não auditada, D-056/D-066): SHA-256, SHA-512, ChaCha20, Poly1305, o AEAD ChaCha20-Poly1305 e a verificação Ed25519 FEITOS (vetores FIPS 180-4 / RFC 8439 / RFC 8032, D-081 a D-083); falta o Argon2id. Vetores e CI em `tests/crypto/` (#80) | CLAUDE | EM CURSO |
| CSPRNG sobre RDRAND/RDSEED + entropia (feito na Fase 8a) | CLAUDE | FEITO |
| Binários assinados: o ELF loader recusa programas sem uma assinatura Ed25519 válida (`E_BADSIG`), com um modo de desenvolvimento explícito para testes | CLAUDE | FEITO (D-084): trailer de 80 bytes, verificação no kernel, assinatura Ed25519 em tempo constante no host, chave local por máquina no xtask, recusa com `E_BADSIG` no `init` e no `process_spawn`. Sem modo sem assinatura (decisão do Rodrigo) |
| Ferramenta no xtask para gerar chaves e assinar o kernel e os programas (a chave privada nunca entra no repositório) | CODEX | TODO |
| Camada de disco encriptado no sistema de ficheiros: password pedida no arranque, chave derivada com Argon2id | CODEX | Implementação pendente. Fuzzing do formato listado em `tests/fuzz-targets.md` |

## Fase 17 — Rede, firewall e IDS
| Tarefa | Dono | Estado |
|---|---|---|
| Driver virtio-net e stack de rede própria: Ethernet, ARP, IPv4, ICMP, UDP, TCP, DHCP e DNS | CODEX | Implementação pendente. Fuzzing de parsers em `tests/fuzz-targets.md` |
| Firewall no kernel: regras por processo, porta e endereço; negar tudo por defeito na entrada (D-057) | CLAUDE | TODO |
| IDS em user space, ligado ao firewall: deteção de scans de portas, floods e padrões suspeitos, com alertas na interface gráfica e no registo de auditoria | CODEX | TODO |
| Mini browser só de texto (HTTP primeiro; HTTPS só quando houver TLS) | CODEX | TODO |

## Fase 18 — Som e gestor de pacotes
| Tarefa | Dono | Estado |
|---|---|---|
| Driver Intel HDA (QEMU: `-device intel-hda`), sons do sistema e um leitor de música simples | CODEX | TODO |
| Gestor de pacotes `kpkg` (install, remove, list, update): pacotes assinados e verificados com Ed25519; as capacidades de cada pacote vêm num manifesto que o utilizador aprova na instalação | CODEX | Implementação pendente. Fuzzing do manifesto em `tests/fuzz-targets.md` |

## Fase 19 — Hardware real
**Objetivo:** arrancar a partir de uma pen USB num portátil real (ThinkPad
T14 Gen 1 AMD: Ryzen, UEFI).
| Tarefa | Dono | Estado |
|---|---|---|
| ACPI (MADT, FADT; desligar e reiniciar), arranque UEFI pelo Limine, temporizadores HPET/TSC | CLAUDE | TODO |
| Drivers xHCI (USB), teclado e rato USB HID, NVMe, framebuffer GOP | CODEX | TODO |
| Guia em `docs/REAL_HARDWARE.md` para gravar a ISO numa pen e testar | CODEX | TODO |
