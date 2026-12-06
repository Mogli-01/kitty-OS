# Renderer da cena

`render::SceneRenderer` compõe a cena D-077 num backbuffer privado BGRA8888.
Desenha fundo, conteúdo com alfa, decorações, nomes confiáveis e barra de
foco com a paleta kitty e cursor próprio acima dessas camadas.
Ainda não desenha a UI da SAK; ao
receber uma cena com UI confiável ativa devolve `TrustedUiRequired`, para
não certificar uma UI que não foi mostrada.

## Fonte e nomes

O construtor recebe uma fonte PSF2 de configuração confiável, com aliases
Unicode e o glifo `?`. A cache de 128 índices (512 bytes) é construída numa
passagem dos aliases. O desenho não volta a percorrer a tabela Unicode.
Aliases repetidos conservam a primeira entrada; sequências de vários
caracteres não se tornam aliases escalares. `TEXT_ACCENTS` partilha os
caracteres não ASCII com a validação do protocolo.

`label_width(nome)` valida o texto D-077 e mede caracteres Unicode, não
bytes, com o padding. Usar essa largura em `WindowServer::admit`. O renderer
volta a verificar a largura e altura antes de desenhar: o nome confiável
nunca é cortado nem substituído. O título da aplicação usa outro estilo,
é cortado ao espaço restante e pode substituir um glifo ausente por `?`,
para um título não bloquear o serviço. O nome da barra vem do init, não do
título. Os testes usam fontes sintéticas; não acrescentam uma fonte de
produto nem substituem a ligação futura dos recursos reais e do TrueType.

## Pixels e dano

O mapeamento implementa `PixelSource::read_pixels(offset, output)`: copiar
exatamente os bytes pedidos para memória do compositor, ou devolver erro.
O backend nativo tem de dar semântica definida às leituras enquanto a
aplicação escreve. Não criar uma slice Rust imutável sobre essas páginas.
O renderer usa blocos privados de até 512 B e só interpreta BGRA como cor,
com geometria vinda da cena e tamanho de MEMORY já verificado pelo servidor.
Erro de leitura inclui WindowTarget para o dono poder isolar o cliente.

A alocação do backbuffer é falível e única, com máximo de 64 MiB. Não há
alocação por quadro dentro do renderer; os backends têm os seus contratos.
As regiões de dano são recompostas por ordem fundo→topo, recortadas ao
conteúdo e à região, preservando o resto da imagem. A barra é desenhada
depois das janelas, fora das áreas das aplicações; o cursor fica acima da barra.
Sem COMMIT, só há decoração.
Uma submissão totalmente oculta pode ser adotada como imagem atual para
uma exposição posterior; um COMMIT sem pixels alterados também pode acabar.

O primeiro desenho, ou um desenho após falha, recompõe a cache completa.
Antes do primeiro sucesso ou depois de uma falha parcial, `surface()` dá
`NotRendered`. Um `RenderedFrame` contém a imagem privada completa e as
**regiões efetivas** a copiar; estas podem ser maiores que `Frame::damage`
para inicializar/recuperar a cache. Não usar apenas o dano da cena nesse caso.
As vistas emprestam o renderer e não sobrevivem a um novo desenho mutável.

## Cursor e ciclo de apresentação

O cursor original de 16 × 16 é uma imagem constante do compositor, com
contorno escuro, interior claro e hotspot (0, 0), à escala 1:1. Não aceita
imagem/hotspot/visibilidade de clientes D-077. `WindowScene::pointer_position`
fornece a posição já validada e limitada pelo router. Começa oculto, aparece
no primeiro sample aceite e desaparece em `lost`, até ao próximo sample.
Eventos recusados não alteram essa posição.

`SceneRenderer::needs_render(scene)` inclui cache inválida, dano da cena e
mudança de posição/visibilidade do cursor. O ciclo deve apresentar quando
esse método **ou** `WindowServer::has_pending_frames()` forem verdadeiros:
um COMMIT sem dano também precisa de conclusão. Não depender apenas de
`scene.damage()`, pois o movimento do cursor não altera conteúdo da cena.
Consultar após INPUT e entre rondas limitadas de pedidos; não há ciclo nativo
neste PR.

O renderer acrescenta os limites antigo/novo do cursor às regiões efetivas,
recompõe o fundo nessas zonas e desenha o sprite no fim, com coordenadas
locais à região. Não acumula alfa nem deixa rasto. A perda de input recompõe
a zona anterior. Falha de apresentação invalida toda a cena no servidor,
mesmo que o backbuffer privado esteja completo; a tentativa seguinte copia
um quadro completo com a posição mais recente. Usar o mesmo renderer em
cada apresentação; se outro backend consumir o dano, recriar o renderer
antes de voltar a usar a cache.

## Apresentação e pendências

Dentro de `present_with`, chamar `render`, copiar `RenderedFrame::regions`
de `RenderedFrame::surface` para DISPLAY e **só depois** devolver Ok. Render
não é apresentação. Uma falha impede novos ACKs e a certificação de
visibilidade. O backend real ainda tem de cumprir a cópia/finalização do
framebuffer e a posse/revogação da lease; os testes copiam buffers no host.

Faltam UI/gestos confiáveis, recursos de fonte reais,
adaptadores MEMORY/INPUT/DISPLAY e allocator, texto (#257), executável
assinado Ring 3, hardware e revisão completa da Fase 13. Os controlos da
futura UI devem usar o layout da última imagem apresentada, com identidades
geracionais, em vez de hitboxes calculadas de uma lista viva alterada por
pedidos de fundo antes de ser redesenhada.
