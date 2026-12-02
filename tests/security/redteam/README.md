# Testes de regressão de segurança

O workflow executa os testes defensivos registados no manifesto. Cada
caso tem um identificador estável. Em QEMU, o runner valida os
marcadores da série e o estado de saída e a CI desativa a rede. A
proteção de memória, as syscalls, a aleatoriedade e a invalidação
do TLB são verificadas em BIOS e UEFI com quatro CPUs. Um ensaio UEFI
separado verifica a posse PCI, DMA e MSI com o controlador AHCI emulado. O
teste FAT32 confirma no host que as leituras e procuras reutilizam
os checkpoints da cadeia. Um erro de compilação, um timeout ou um
teste ausente faz falhar o job.

- `checks` lista os identificadores implementados no runner.
- `open_issues` regista exceções para acompanhamento. Cada entrada tem
  `check` e `issue` (número da issue). A ligação indica a área do teste.
  A issue #216 aguarda uma regressão específica para o limite de geração.

Para repetir em QEMU:

```sh
python3 tests/security/redteam/run.py
```

O formato da ronda e a coordenação de falhas estão em
[REDTEAM.md](../../../docs/REDTEAM.md).
