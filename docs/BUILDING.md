# Compilar e experimentar o kitty-OS

## Preparar as ferramentas

Instale Git, Rust com `rustup` e QEMU x86_64. O ficheiro
`rust-toolchain.toml` fixa o nightly, o target e os componentes. Na
raiz do repositório, `rustup toolchain install` instala essa versão.

Em Ubuntu 24.04, instale QEMU, OVMF e xorriso com o gestor de pacotes.
OVMF fornece o firmware UEFI. xorriso cria a ISO híbrida de BIOS e UEFI.

```sh
sudo apt-get update
sudo apt-get install --no-install-recommends qemu-system-x86 ovmf xorriso
```

`KITTY_QEMU` pode indicar o executável do QEMU. `KITTY_OVMF` pode
indicar a imagem de código OVMF caso a deteção automática falhe.
`KITTY_OVMF_VARS` indica o template de variáveis correspondente; o xtask
copia-o para `build` em cada arranque, sem alterar o template. Use-o com
`KITTY_OVMF` em ensaios de FAT32 gravável, para que o firmware não use o
próprio disco como armazenamento emulado de variáveis (`NvVars`).
`KITTY_XORRISO` permite indicar o executável usado para criar a ISO.
`KITTY_QEMU_CPU` permite indicar o modelo de CPU e os seus modificadores.
O modelo por omissão é `max`.

## Arrancar no QEMU

```sh
cargo xtask run --release         # UEFI, com janela do QEMU
cargo xtask run --bios --release  # BIOS, a partir da ISO
cargo xtask test --release        # teste automático em UEFI
cargo xtask test --bios --release # teste automático em BIOS
```

`cargo xtask iso --release` escreve `build/kitty-os.iso`. O xtask obtém
a versão de Limine fixada pelo projeto na primeira preparação da imagem.

Em BIOS e UEFI release, a CI testa o arranque sem RDSEED nem RDRAND.
Para repetir em UEFI, corre o comando abaixo. Acrescenta `--bios` para
repetir com SeaBIOS.

```sh
KITTY_QEMU_CPU=max,rdseed=off,rdrand=off cargo xtask test --release \
  --expect 'WARNING: no trusted hardware RNG, weak entropy' \
  --expect '[rng] random_fill self-test passed from ring 3'
```

## Verificar o arranque de vários CPUs

Usa `--cpus` para definir o número de CPUs virtuais do QEMU.

```sh
cargo xtask test --cpus 4 --expect '[smp] 4 of 4 CPUs online (0 refused, 0 skipped, 0 silent)'
cargo xtask test --cpus 4 --features selftest-smp-refuse --expect '[smp] 3 of 4 CPUs online (1 refused, 0 skipped, 0 silent)'
```

Acrescenta `--bios` para testar com SeaBIOS ou `--release` para usar o
kernel otimizado. A Fase 9a verifica que os CPUs adicionais arrancaram e
ficaram estacionados. A execução de threads nesses CPUs pertence à Fase 9b.

## Ver o ecrã de boas-vindas

```sh
cargo xtask run --release --splash         # UEFI
cargo xtask run --release --bios --splash  # BIOS
cargo xtask iso --release --splash         # build/kitty-os.iso
```

A opção inclui o ecrã animado no kernel. Durante seis segundos, o gato
pisca duas vezes, a barra avança e aparece «A iniciar o kittyOS».
A animação corre enquanto o núcleo continua a arrancar. A seguir, o
kernel entrega o ecrã à consola. O arranque normal segue
diretamente para a consola. Se faltar o ecrã ou o temporizador necessário,
o kernel prossegue com o arranque.

A [pré-visualização](../assets/boot/kitty-welcome-preview.gif) também pode
ser vista fora do QEMU. Para atualizar a imagem embutida após editar o
PNG, usa `python3 assets/boot/encode-splash.py` com Pillow no host.

## Experimentar a animação do Pantufa

Seleciona uma animação por arranque. `--pantufa` usa as etapas do núcleo e
`--splash` mostra a mensagem de boas-vindas durante seis segundos.

```sh
cargo xtask run --release --pantufa
cargo xtask run --release --bios --pantufa
cargo xtask iso --release --pantufa
```

A animação é opcional. O núcleo continua o arranque enquanto o Pantufa
ocupa o ecrã. Com o núcleo pronto, o gato salta para o logótipo e dá
lugar à consola de texto. A montagem do initrd acende a pegada de
ficheiros. Os diagnósticos continuam disponíveis pela porta série.

O ecrã requer um framebuffer BGRA8888 com pelo menos 320×180 píxeis.
Usa o perfil release para ver a animação com fluidez. A implementação
usa ponto flutuante por software e pode saltar frames em builds de
depuração ou num emulador lento.

## Empacotar um initrd

Crie uma pasta com ficheiros regulares e diretórios. Pode gerar o arquivo
no host com GNU tar e passá-lo à preparação da imagem.

```sh
mkdir -p initrd-root/etc
printf 'kitty-OS\n' > initrd-root/etc/kitty.txt
tar --format=ustar -cf initrd.tar -C initrd-root .
cargo xtask iso --release --initrd initrd.tar
cargo xtask run --release --initrd initrd.tar
```

O xtask aceita arquivos entre 1 byte e 128 MiB e valida-os com o VFS
antes de os incorporar como `/boot/initrd.tar`. A configuração do Limine
identifica o módulo como `kitty-initrd`. O núcleo confirma a receção do
módulo com `[initrd] module validated` na consola série.

Depois de validar o arquivo USTAR e criar o índice, o VFS confirma a
montagem com `[vfs] initrd mounted read-only`. Um arquivo recusado pelo
VFS produz `[vfs] initrd archive rejected` e o kernel continua o arranque.

```sh
cargo xtask test-initrd --release        # UEFI
cargo xtask test-initrd --bios --release # BIOS
```

O teste verifica a leitura de `/etc/kitty.txt`, um arquivo com checksum
inválido e um arranque sem módulo. Os logs e meios do teste ficam em
`build/initrd-tests/<firmware>-<perfil>/`.

## Experimentar a primeira shell

O exemplo no host usa a entrada e saída padrão:

```sh
cargo run -p kitty-shell --example host_shell
```

Escreve `help` ou `echo "olá mundo"`. O teste seguinte envia teclas
pelo monitor do QEMU, passa-as pelo driver PS/2 do núcleo e entrega à
shell, executada no host, o texto que o driver produziu:

```sh
cargo xtask test-keyboard --release
cargo xtask test-keyboard --release --bios
```

O teste verifica Ctrl+C, Backspace, setas, Enter e texto acentuado.
Para usar a shell dentro do kitty-OS com a ABI dos PRs #101/#102:

```sh
cargo xtask shell-initrd
cargo xtask run --release --initrd build/shell/shell.tar
cargo xtask test-shell --release
cargo xtask test-shell --release --bios
cargo xtask test-shell --release --pantufa --cpus 4
```

O arquivo contém o ELF estático `/sbin/init` e `etc/kitty.txt`.
O empacotamento compila o init com flags próprios para conservar o formato
`ET_EXEC` também quando o núcleo é compilado em PIE. No QEMU, podes
executar `help`, `echo "olá mundo"` e `cat etc/kitty.txt`. A consola
de arranque apresenta a linha editada ao premir Enter. A edição usa
o layout PT-PT. A série preserva UTF-8 e identifica as linhas do
utilizador com o prefixo `[u]`.

## Verificar o layout ELF do kernel

```sh
cargo xtask test-kernel-elf --release --expect-pie
```

O teste verifica o alinhamento ELF, a separação por página, W^X e a
localização da entrada. Também recusa imagens que declarem um
interpretador externo ou peçam uma pilha executável. Indica se a imagem
é `ET_EXEC` ou `ET_DYN`. Ao testar a transição para PIE, acrescenta
`--expect-pie` para exigir `ET_DYN`. A verificação lê o ficheiro
compilado. A confirmação do deslocamento efetivo exige arrancar o
kernel com o Limine.


## Ler uma imagem de disco na shell

O xtask pode ligar uma imagem raw ao QEMU como disco virtio só de leitura.
A opção aceita um ficheiro regular não vazio, com sectores completos de
512 bytes. A feature `disk-fs` monta a partição GPT número 1, em FAT32, no
diretório `disk` da raiz do initrd. Uma entrada initrd já chamada `disk`
impede a montagem; uma imagem inválida é recusada sem impedir o arranque.

Para experimentar com uma imagem sintética do projeto:

```sh
cargo xtask shell-initrd
python3 tests/storage/make_fixture.py --raw build/kitty-disk.img
cargo xtask run --release --pantufa --cpus 4 --features disk-fs \
  --initrd build/shell/shell.tar --disk build/kitty-disk.img
```

Na shell, escreve `cat disk/KITTY.TXT`. O ficheiro contém uma sequência
de A, B e C em clusters separados. A imagem não recebe escritas.
Acrescenta `--bios` para usar SeaBIOS. Sem `--disk` e `disk-fs`, podes
continuar a usar o comando anterior com apenas o initrd.

O ensaio automático envia o comando pelo teclado e confirma todos os
bytes e o regresso ao prompt, depois da animação do Pantufa:

```sh
cargo xtask test-shell --release --pantufa --cpus 4 --features disk-fs \
  --disk build/kitty-disk.img
```

`--disk` está disponível em `run`, `test` e `test-shell`. Os comandos que
só produzem ISO/ESP não incorporam a imagem de dados. A opção usa formato
raw explícito, sem deteção automática, e abre o disco só de leitura no
QEMU. Só a partição 1 é montada nesta etapa; não há escrita nem hotplug.


## Overwrite FAT32 sobre NVMe em QEMU

```sh
cargo xtask test-nvme-fat-write --release --bios
cargo xtask test-nvme-fat-write --release
```

O runner cria imagens GPT/FAT32 descartáveis e recusa `--disk`, `--initrd`
e `--expect-panic`. Exercita 512/4096 bytes nativos: GPT primária/reserva,
ARCHIVE inicialmente limpo, ficheiro fragmentado, flush, finish/remount e
uma escrita deixada sem finish. Verifica as recusas de volume sujo, espelhos
divergentes, clusters cruzados, ficheiro/partição/backend só de leitura e
BAR MSI-X protegido. Cada caso exige o retorno de DMA quando aplicável e
a comparação da imagem inteira no host, incluindo as regiões não alteradas.
Não ativa escrita nos mounts de processos.

UEFI exige um template de variáveis. A deteção automática procura-o junto
do firmware conhecido. Ao usar um caminho de código explícito, indique o
VARS correspondente, por exemplo em Ubuntu:

```sh
KITTY_OVMF=/usr/share/OVMF/OVMF_CODE_4M.fd \
KITTY_OVMF_VARS=/usr/share/OVMF/OVMF_VARS_4M.fd \
cargo xtask test-nvme-fat-write --release
```

OVMF pode reparar a GPT primária de uma imagem gravável antes do kernel.
Nesse caso, o runner compara com a GPT completa gerada pelo oracle e continua
a comparar todos os bytes; não ignora a região GPT. O percurso de recuperação
pela reserva é exigido em BIOS e nos ensaios UEFI só de leitura. Um QEMU sem
BAR NVMe exclusivo anuncia os casos saltados e continua a verificar a recusa
do BAR protegido; os testes de host verificam as flags das fixtures na CI.
