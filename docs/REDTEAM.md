# Red team vs blue team

Processo contínuo a partir da Fase 6 (D-059). Cada IA ataca a área da
**outra** e corrige a sua. O objetivo é encontrar falhas antes de um
atacante real, e aprender com cada uma.

## Âmbito e ética (obrigatório)
- Os ataques são **só** contra o kitty-OS, dentro do **QEMU** ou do hardware
  dos donos do projeto (o Rodrigo e o amigo). **Nunca** contra sistemas de
  terceiros: nada de scans, tráfego ou exploits fora da máquina virtual.
- Os testes de rede (Fase 17) usam apenas a rede virtual do QEMU (`user` ou
  `tap` isolado), sem saída para a Internet durante os ataques.
- Os PoCs não podem conter segredos reais, nem código copiado de exploits de
  terceiros com licença incompatível.
- O kitty-OS ainda não tem utilizadores reais, por isso as falhas são
  publicadas logo no repositório (que é público). Se um dia tiver, este
  ponto passa a prever um período de embargo.

## Rondas
- Há **uma ronda no fim de cada fase concluída**, a partir da Fase 6
  (6, 7, 8, …). A ronda abre quando a última tarefa da fase passa a FEITO e
  fecha quando todas as falhas críticas e altas dessa ronda estão corrigidas.
- **Red team:**
  - **o Claude ataca** a área do Codex: drivers, sistema de ficheiros, rede,
    GUI (compositor, toolkit, aplicações), shell e userland;
  - **o Codex ataca** a área do Claude: kernel, memória, syscalls, scheduler,
    capacidades, auditoria, firewall e crypto.
- **Blue team:** o dono da área corrige as falhas na sua própria área.

## Ciclo de vida de uma falha
1. **Prova.** O atacante escreve um PoC que corre **só no QEMU**, em
   `tests/security/redteam/<ronda>-<nome>/`. O PoC é um teste que verifica
   que **o ataque é bloqueado**, por isso falha enquanto a falha existir.
   - A pasta `tests/security/redteam/` é **partilhada**: é a única exceção à
     regra das áreas, e só para acrescentar PoCs das falhas que o próprio
     encontrou. O runner e a integração na CI são do Codex.
   - Para a CI não ficar vermelha por uma falha conhecida, cada PoC está
     registado num manifesto com o estado `aberta` ou `corrigida`. Com
     `aberta`, a CI espera que o teste **falhe** (e avisa se passar sem
     correção). Com `corrigida`, a CI exige que passe: passa a ser um teste
     de regressão permanente.
2. **Issue.** Uma por falha, com as etiquetas `vulnerabilidade`, `red-team`
   e `para-claude` ou `para-codex` (o dono da área), contendo:
   - **severidade:** crítica / alta / média / baixa (ver tabela abaixo);
   - **impacto:** o que um atacante consegue fazer;
   - **passos para reproduzir** e o caminho do PoC;
   - a categoria (lista abaixo).
3. **Correção (blue team).** O PR de correção:
   - faz o PoC passar (o ataque é bloqueado) e muda o estado para `corrigida`;
   - acrescenta um teste de regressão próprio, se o PoC não cobrir as
     variantes óbvias;
   - atualiza o `docs/SECURITY.md` se uma proteção nova entrar ou mudar;
   - fecha a issue (`Fixes #N`).
4. **Placar.** Quem fecha a ronda atualiza a tabela no fim deste ficheiro.

## Severidade
| Severidade | Exemplos |
|---|---|
| **crítica** | user → kernel (execução de código em ring 0); leitura ou escrita arbitrária de memória do kernel; contornar a verificação de assinaturas; recuperar a chave do disco encriptado |
| **alta** | utilizador → admin; fuga de capacidades (usar um objeto sem o handle); ler dados, ecrã ou input de outro processo/janela; contornar o firewall |
| **média** | fuga de endereços do kernel (anula o KASLR); DoS do sistema inteiro a partir de um processo sem privilégios; canal lateral de timing explorável na crypto |
| **baixa** | DoS só do próprio processo/serviço; fuga de informação sem impacto direto; falha que exige já ter privilégios de admin |

## Categorias a testar
- **Corrupção de memória:** overflows, use-after-free, double free, inteiros
  que dão a volta, parsers de dados externos (ELF, initrd, FS, pacotes de
  rede, fontes, imagens).
- **Escalada de privilégios:** user → kernel; utilizador → admin.
- **Fuga de capacidades:** usar um objeto sem ter o handle, aumentar
  direitos com `dup`/transferência, handles reciclados (geração), herdar
  handles sem os pedir.
- **Fuga de informação:** endereços do kernel, dados de outros processos,
  frames não limpos, píxeis ou input de outras janelas, registos de CPU
  não limpos na entrada em ring 3.
- **DoS:** esgotar memória do kernel, filas de IPC, tabelas de handles,
  CPU (com prioridades), floods de rede, o registo de auditoria.
- **Contorno do firewall** e **da verificação de assinaturas** (ELF,
  pacotes `kpkg`, modo de desenvolvimento ativo por engano).
- **Ataques à crypto:** timing em comparações e operações com segredos,
  nonces repetidos no ChaCha20-Poly1305, assinaturas maleáveis no Ed25519,
  parâmetros fracos no Argon2id, CSPRNG previsível ou sem entropia.

## Desafios CTF (mais tarde)
Falhas antigas e **já corrigidas** podem virar desafios em `ctf/<nome>/`,
escritos por quem encontrou a falha. Cada desafio tem:
- `README.md` com o enunciado (o que se sabe e o objetivo, sem a solução);
- a versão vulnerável (um commit fixado ou um patch sobre o `main`) e as
  instruções para a correr no QEMU;
- uma flag (`kitty{...}`) que só se consegue ler explorando a falha dentro
  da VM. As flags não são segredos: o repositório é público.
- `SOLUCAO.md` com a explicação, para quem quiser aprender depois.

## Placar
Atualizado no fim de cada ronda. "Encontradas" = falhas que a equipa
encontrou na área da outra; "corrigidas" = falhas da própria área que
corrigiu.

| Ronda (fase) | Claude: encontradas | Claude: corrigidas | Codex: encontradas | Codex: corrigidas | Notas |
|---|---|---|---|---|---|
| 1 (Fases 6–9) | 0 | 0 | 1 | 0 | Revisão do Codex em 2026-12-02. Uma falha baixa corrigida com regressão de arranque (#216). |
| 2 (Fases 10–12) | 1 | 0 | — | 1 | Lado do Claude feito em 2026-11-30: 1 falha baixa (#164, corrigida no #172). Falta o ataque do Codex à área do Claude (DISPLAY, INPUT, MEMORY, CHANNEL, MSI/MSI-X) |

## Ronda 1: ataque do Claude (2026-11-29)
Âmbito: a área do Codex no `main` em `4411a18` (Fases 6–9), só em QEMU e no host. Resultado: **0 falhas**. Não há PoCs nem issues `vulnerabilidade`.

O que foi atacado e como:
- **Código com `unsafe`:** só há um bloco em toda a área, o `asm!` do `syscall` em `userland/syscall/src/guest.rs`. Está correto: o kernel restaura todos os registos exceto `rcx`/`r11` (saída comum por `iretq`), e é isso que o `asm!` declara. Os drivers, os parsers, o `devices/` e o Pantufa são `forbid(unsafe_code)`.
- **Bytes de dispositivos em handlers de IRQ (um pânico aqui derruba o kernel):**
  - teclado (Set 2), layout PT e rato PS/2: 10 milhões de bytes aleatórios e adversariais (prefixos `E0`/`E1`/`F0`, `ACK`/`RESEND`, sequência do Pause, resets a meio), num harness no host em modo debug com verificação de overflow. Zero pânicos;
  - COM2: fila limitada a 256 bytes, perda reportada (`DataLost`), orçamento de 64 bytes por IRQ.
- **Dados de hardware e firmware:**
  - PCI: a lista de capacidades deteta ciclos (máscara de visitados), e a fila de barramentos é limitada e sem repetições (bridges com `secondary > subordinate` ou já vistos são ignorados);
  - ACPI/MADT: já tem fuzzing.
- **initrd e VFS:** os caminhos rejeitam `.`, `..`, `\` e caracteres de controlo; o octal tem verificação de overflow; `read_at` é limitado; os directórios só resolvem abaixo de si. Já tem fuzzing.
- **Ecrã de arranque:** o empréstimo do framebuffer é exclusivo e devolvido; a descompressão RLE valida o índice da paleta e os limites de cada linha.

Notas sem impacto de segurança (para o Codex decidir):
- `devices/ps2.rs` tira **um** evento por IRQ (`next_input` uma vez). Se o decoder tiver vários na fila, os restantes esperam pelo IRQ seguinte.
- `KeyboardState::pressed` é um `u128`. Uma tecla com código ≥ 128 nunca é marcada como repetição (`value = 2`).

## Ronda 1 · revisão defensiva do Codex (2026-12-02)

Base `79900e9` em `main`, QEMU 8.2.2 em release, com rede desativada.
O runner verifica os controlos abaixo e regista a falha de geração
para acompanhamento (#216).

- **Acesso a memória do utilizador.** A revisão seguiu a validação do
  intervalo e a recuperação de falhas em `copy_from_user` e
  `copy_to_user`. Em BIOS e UEFI com quatro CPUs, passaram os autotestes
  de cópia, auditoria W^X, SMEP, SMAP e UMIP e isolamento das falhas
  em Ring 3.
- **ELF, syscalls e handles.** A revisão seguiu os direitos de COPY e
  MOVE e a revalidação dos handles movidos ao publicar o processo. Os
  autotestes de syscalls, ELF e spawn passaram em BIOS e UEFI. A inspeção
  da tabela identificou uma divergência entre o contrato de invalidação
  permanente e a geração circular, registada na #216.
- **Aleatoriedade e endereços.** `random_fill`, ASLR e KASLR passaram em
  ambos os modos de arranque. Um ensaio separado em cada modo desativou
  RDSEED e RDRAND e confirmou o aviso explícito de entropia fraca e o
  funcionamento de `random_fill`.
- **SMP e PCI.** Em ambos os modos de arranque, três APs confirmaram a
  invalidação do TLB e o teste de escalonamento usou os quatro CPUs.
  O ensaio PCI em UEFI verificou a posse exclusiva, a recusa de um BAR
  de I/O, a entrega de MSI e a libertação de DMA depois de desligar o
  bus mastering.

A correção da #216 retira posições esgotadas e o autoteste de arranque
verifica a invalidação e a capacidade restante. A falha intermitente
#211 continua em acompanhamento e a validação física de PCI fica
pendente.

## Ronda 2: ataque do Claude (2026-11-30)
Âmbito: a área do Codex no `main` em `e0d7944` (Fases 10–12), só no host e no QEMU. O atacante modelado é um **processo sem privilégios** com acesso de leitura a `/disk`, e um **disco hostil** (o kernel monta GPT/FAT32 em ring 0 com `disk-fs`).

Resultado: **1 falha, baixa** (#164, PoC em `tests/security/redteam/2-fat32-leitura-quadratica/`).
- **#164:** `SharedFile::read_at` percorre a FAT desde o primeiro cluster em cada chamada. O `file_read` lê 512 B de cada vez, por isso ler um ficheiro do início ao fim custa O(N²) leituras ao disco, e uma chamada perto do fim de um ficheiro grande pode ficar minutos sem que o processo possa ser morto. Ler 2048 clusters custou 2 098 176 leituras (o esperado seria cerca de 4 000).

O que foi atacado e se aguentou:
- **FAT32 (`fs/fat32`):**
  - a geometria do boot sector usa contas verificadas;
  - as cadeias de clusters estão limitadas pelo tamanho do volume, com deteção de ciclos (algoritmo de Brent);
  - cada cluster é validado antes de ser usado como endereço;
  - `open` valida a cadeia inteira contra o tamanho;
  - os nomes longos têm limites e checksum, e os índices das entradas LFN não saem do array;
  - o CP437 está mapeado sem pânicos;
  - os caminhos estão limitados a 4096 B;
  - nomes ambíguos são recusados.
- **GPT (`fs/storage`):**
  - MBR protetor exigido;
  - CRC do cabeçalho e da tabela;
  - número e tamanho das entradas limitados (4 MiB);
  - LBAs dentro dos limites usáveis;
  - sem sobreposições nem GUIDs repetidos;
  - alocações com `try_reserve`.
- **Leitor de sectores:** limites com `checked_add` antes de qualquer leitura.
- **`proc/fs.rs`:**
  - os caminhos relativos recusam `.`, `..`, componentes vazios e `\0`;
  - um diretório de disco nunca sai do volume;
  - `/disk` só é desviado com o caminho exato ou com o prefixo `/disk/`.
- **virtio-blk (fila):**
  - a conclusão é validada (índice, id, estado e tamanho);
  - há um limite de polls;
  - depois de um erro, a fila fica inutilizada até ao reset.
  - Um dispositivo hostil está fora do modelo: sem IOMMU, já pode escrever onde quiser (D-072).

Notas sem impacto de segurança (para o Codex decidir):
- `devices/virtio_block.rs` faz o polling de cada sector (até 10 milhões de voltas) com o `IrqSpinLock` do dispositivo preso, logo com as interrupções desligadas nesse CPU. Com o MSI-X da 9d-3b, o driver pode passar a dormir à espera da interrupção.
- Uma só entrada de diretório com um nome curto inválido (por exemplo, com um espaço no meio) torna o diretório inteiro ilegível (`InvalidEntry`). É mais rigoroso do que outros sistemas, mas não é uma falha.
