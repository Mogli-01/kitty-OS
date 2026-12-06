# Dispatcher do compositor

`kitty-compositor` é uma biblioteca `no_std` e sem `unsafe` que liga o
protocolo D-077, as sessões/buffers de cada cliente e a cena autoritativa.
Ainda não é um executável nem apresenta píxeis no DISPLAY nativo.
O renderer da cena em backbuffer privado está em [RENDERING.md](RENDERING.md).
O seletor com rato da SAK está em [TRUSTED_UI.md](TRUSTED_UI.md).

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

COMMIT guarda uma submissão e dano. `present_with(callback, clock)` cria
uma vista Frame imutável; `Frame::buffer(target)` seleciona a submissão
seguinte (ou devolve o buffer atual se não houver uma nova). Inspecionar
metadados ou usar `Frame::displayed` não seleciona nada. O callback é código
**confiável** do compositor: tem de desenhar a cena/dano e concluir a
apresentação no DISPLAY antes de devolver Ok. Uma aplicação nunca fornece
este callback. Não há recibo público que possa ser reutilizado.

Só depois desse sucesso são consumidas as submissões selecionadas. RELEASE
precede FRAME_DONE, com clock consultado depois da apresentação. O primeiro
quadro não liberta um buffer e uma atualização do mesmo slot também não.
A segunda submissão inicial e janelas ignoradas mantêm dano para um quadro
posterior. O relatório indica quantas foram adotadas e quantas continuam
pendentes. A apresentação não aloca nem lê novos pedidos durante o callback.

Se o backend falhar, os slots/mapeamentos e eventos anteriores conservam-se
e o ecrã inteiro fica inválido para obrigar a redesenhar na tentativa
seguinte. Isto não desfaz uma escrita parcial no ecrã físico. Falha/regressão
do clock final fecha os recursos sem inventar timestamp nem novos ACKs.
A API não impõe sozinha que um backend cumpra a sua confirmação; os testes
usam backends simulados e um ensaio de DoubleBuffer real **no host**.

A cena distingue geometria alterada de geometria apresentada. O sucesso do
callback, seguido do clock final, confirma presented e inicia os 500 ms das
janelas que mudaram. Janelas inalteradas conservam a marca anterior. Até ao
quadro que mostra um novo foco/UI, o teclado só atualiza estado físico e
SAK, e o rato mantém o gesto mudo. O overlay ainda não mostrado não pode ser
selecionado/fechado. Pedidos de fundo sem troca de foco não engolem teclas.
Uma janela ainda não apresentada também não recebe hover/clicks. Captura de
aplicação inválida fica muda; um arrasto confiável já iniciado pode continuar
na mesma decoração, sem ativar outro controlo.

O ciclo nativo tem de servir dano de cena e input_awaiting_presentation,
mesmo se has_pending_frames for false: a primeira decoração, foco/UI e
barra também precisam de um quadro, mesmo sem COMMIT. Um Ok prematuro do
backend continua a quebrar esse contrato, pelo que a integração nativa tem
de o validar. Erro de desenho não confirma visibilidade.

A base SceneRenderer desenha a cena, nomes e pixels num backbuffer privado,
com regiões efetivas para a cópia de apresentação; não desenha ainda UI/SAK
ou cursor. Continuam pendentes o renderer/UI nativos e layout por destino
(#257; KEY.character fica None),
fonte/nomes completos, controlos confiáveis, adaptadores nativos, allocator
de userland e ensaio assinado em Ring 3. O backend MEMORY tem de fornecer
leituras definidas sob escrita concorrente da aplicação, sem fabricar uma
slice Rust com promessa de imutabilidade sobre esses bytes.

Validação:

```sh
cargo test -p kitty-compositor --locked
cargo miri test -p kitty-compositor --locked
cargo clippy -p kitty-compositor --all-targets --locked -- -D warnings
cargo build -p kitty-compositor --target x86_64-unknown-none --release --locked
cargo fuzz run --fuzz-dir fuzz/graphics window_dispatch -- -max_total_time=15 -timeout=5 -max_len=8192
```
