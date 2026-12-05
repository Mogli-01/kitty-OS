# Dispatcher do compositor

`kitty-compositor` é uma biblioteca `no_std` e sem `unsafe` que liga o
protocolo D-077, as sessões/buffers de cada cliente e a cena autoritativa.
Ainda não é um executável nem apresenta píxeis no DISPLAY.

`WindowServer::new` reserva a tabela de 24 clientes de uma vez com
`try_reserve_exact`. Exige um allocator do chamador. Não há alocação por
pedido dentro do dispatcher; os backends de transporte e mapeamento têm
os seus próprios contratos de recursos. Conservar o servidor em storage
do compositor; não colocar a tabela completa na pilha de 64 KiB de Ring 3.

Só o adaptador autenticado do `init` chama `admit`, com o nome confiável,
a largura completa medida pela fonte real e um canal com exatamente
READ|WRITE. O nome da aplicação nunca vem de pedidos do cliente.

O backend implementa `ClientChannel` com receção/envio não bloqueantes.
Recebe sempre 512 bytes e oito lugares para handles, todos com posse,
mesmo se devolver erro depois de preencher alguns. `MemoryHandle` consulta
tipo, direitos e tamanho reais no kernel. Só MEMORY com exatamente READ|MAP
é aceite. Drop fecha handles; Drop do mapeamento desmapeia e depois fecha.
O dispatcher não fornece um adaptador nativo que imponha estes contratos.

Cada `poll_round` limita cada cliente a 16 envios e 16 receções. Respostas
pendentes suspendem novas leituras desse cliente. `readable_channels`
fornece as fontes admissíveis para `object_wait`; não contorna a
contrapressão. O ciclo nativo deve voltar a consultar após receber pedidos
(podem produzir respostas) e quando `budget_exhausted` estiver ativo,
sem deixar de servir INPUT e DISPLAY entre rondas. Se `stalled` estiver
ativo, usar um timeout limitado para repetir o envio, incluindo E_AGAIN;
não esperar indefinidamente só por leitura de um canal que foi omitido.
E_NOMEM no envio é repetível; na **receção**, qualquer erro além de
E_AGAIN desliga o cliente, conforme D-077.

O relógio é lido por operação e novamente depois de uma mudança de foco/UI
ou perda de input. A leitura posterior sela a fronteira contra input que
chegou durante uma pausa do scheduler. Uma falha/regressão do relógio fecha
todos os clientes e impede reutilizar o servidor. Pedidos de fundo sem
troca de foco não avançam essa fronteira.

Falhas de filas desligam o destinatário sem transferir o input. O chamador
descarta o gesto dos seus controlos quando `InputOutcome::interrupted`
estiver ativo. `scene`, títulos, nomes e buffers têm apenas vistas de
leitura; não há acesso mutável às sessões ou aos filtros.

COMMIT guarda uma submissão e dano. `pending_frame` permite examiná-la,
mas esta biblioteca ainda não consome a submissão, não faz FRAME_DONE
nem RELEASE e não declara uma frame apresentada. A integração seguinte
precisa de uma transação de desenho/apresentação real e de contabilizar a
visibilidade da geometria e da UI confiável antes de admitir cliques.
Também faltam layout de texto por destino (`KEY.character` fica None),
fonte/nomes completos, controlos confiáveis, adaptadores nativos,
allocator de userland e ensaio assinado em Ring 3.

Validação:

```sh
cargo test -p kitty-compositor --locked
cargo miri test -p kitty-compositor --locked
cargo clippy -p kitty-compositor --all-targets --locked -- -D warnings
cargo build -p kitty-compositor --target x86_64-unknown-none --release --locked
cargo fuzz run --fuzz-dir fuzz/graphics window_dispatch -- -max_total_time=15 -timeout=5 -max_len=8192
```
