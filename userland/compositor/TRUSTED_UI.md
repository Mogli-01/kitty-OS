# Seletor confiável da SAK

Ctrl+Alt+Del abre a UI pela política existente da cena. O renderer desenha
um ecrã opaco com cabeçalho kittyOS/SAK, nomes confiáveis completos, títulos
em linha separada e controlos Voltar, < e >. Clicar numa linha escolhe essa
janela; Voltar restaura o foco anterior se continuar válido. O clique é
confirmado ao soltar o botão esquerdo dentro do mesmo controlo.

A lista de até 96 identidades geracionais é congelada quando a SAK abre,
por ordem topo→fundo. Pedidos de fundo não inserem linhas nem mudam a sua
posição. Uma janela removida conserva a sua linha desativada, com Fechada.
A ação volta a verificar a identidade na cena antes de mudar o foco; nunca
seleciona uma janela que reutilizou o índice. Reabrir a SAK atualiza a lista.

O viewport tem de ter largura >=92 e espaço para cabeçalho/rodapé de 15
pixels e pelo menos uma linha de nome. A altura de linha inclui nome e
título quando cabem; em modo compacto omite o título, nunca corta o nome.
A fonte, nomes e dimensões são validados antes de escrever a cache. Falta
fonte/geometria válida dá erro, sem confirmar um placeholder.

## Desenho e input

A UI só lê metadados. Não chama PixelSource nem seleciona/adota buffers de
aplicações ocultas, que ficam pendentes. Cada desenho da UI recompõe o ecrã
completo em memória privada; o cursor fica acima. Não há alocação por quadro,
evento ou página. Um cliente com erro de leitura de pixels não prende a UI.

O layout candidato é privado ao Frame e ao renderer. Só present_with o
publica depois do Ok do backend e do relógio posterior à cópia DISPLAY.
Erro de desenho/cópia invalida controlos; o servidor pede redesenho completo.
Um callback genérico sem candidato também não ativa controlos. Não há
recibo público reutilizável nem uma API para injetar ações da UI.

Os controlos usam o último layout confirmado, não a lista viva. Trocar
página exige pintura antes de admitir ações na página nova. Uma mudança
de layout cancela gestos anteriores e conserva a fronteira temporal:
eventos com timestamp <= ao da nova apresentação são descartados. Repetir
uma pintura com os mesmos controlos conserva a captura e a fronteira
anterior; pedidos de fundo não cancelam um clique legítimo.

Depois de abrir/trocar/perder input ou falhar apresentação, é necessário
observar botões neutros antes de um novo clique. Botões adicionais, soltar
fora do destino, ou perder a rota confiável cancelam a
ativação. Não há passagem do gesto para uma aplicação nem repetição numa
janela diferente. Fechar a UI volta a exigir apresentação antes de input
normal, usando a política existente da cena.

O ciclo futuro deve usar server.needs_presentation(renderer): inclui dano,
cursor e COMMIT sem dano fora da UI; buffers ocultos pendentes não provocam
um ciclo de redesenho. Ao fechar a UI a cena é invalidada e esses buffers
voltam a ser considerados. O backend nativo tem de concluir a cópia DISPLAY
antes do Ok; os testes de biblioteca usam um ecrã simulado no host.

## Pendências

Navegação por teclado, refresh explícito sem reabrir, CLOSE_REQUEST/fecho de
aplicações, fonte de produto, adaptações nativas e executável Ring 3 ainda
não estão ligados. O seletor com rato não conclui a revisão de segurança
nem a validação em hardware da Fase 13.
