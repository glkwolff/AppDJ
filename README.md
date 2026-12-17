# AppDJ

Produção musical guiada por IA, em Rust. A IA **não gera áudio**: ela trabalha como copiloto dentro de uma
estação de trabalho. Você diz o que quer ("coloca um baixo acid no drop", "mixa essas duas com troca de graves"),
ela devolve **2–4 opções concretas** de edição, você **ouve cada uma** e aplica a que gostar (com desfazer).
A ideia é ser, para a produção musical, o que o Cursor foi para a edição de código: a IA propõe diffs e você decide.

> Estado atual: **MVP funcional em terminal** (REPL). Ainda não tem interface gráfica. Veja "Limitações" e "Próximos passos".

## O que já funciona

- **Importar músicas/stems/loops** (WAV, MP3, FLAC, OGG, M4A/AAC, AIFF) com análise automática:
  BPM, fase do primeiro beat, tonalidade + código Camelot, pico/RMS e energia por compasso.
  Com o **FFmpeg** instalado, qualquer formato que ele abra também entra (WebM/Opus de gravação do celular, vídeos etc.).
- **"Ouvido"**: transforma áudio em números e instruções que a IA consegue usar (ela não ouve áudio):
  - `/voz`: beatbox vira padrão de bateria (kick/snare/hat em passos de 16 avos); cantarolado vira notas
    (altura via YIN, encaixadas na escala do projeto). Oferece uma versão fiel e uma simplificada.
  - `/ref`: mede um trecho de uma música de referência (equilíbrio em 9 bandas, brilho, dinâmica, ataque/decaimento,
    densidade de ataques, altura do grave, BPM/tom quando confiáveis, padrão de bateria) e mostra isso para a IA.
  - `/comparar`: renderiza o seu projeto e compara com a referência ou o esboço; dá uma nota e dicas concretas
    ("médios 500 Hz–1 kHz abaixo 6.7 dB", "sons mais curtos: aumente o decaimento"), que vão junto no próximo pedido.
  - `/falar`: transcreve um pedido falado com o **whisper.cpp** instalado e manda o texto à IA.
- **Separar elementos** (`/separar`): tira o vocal (acapella), o instrumental, a bateria, o baixo e "outros" de um
  trecho de música; cada stem entra na biblioteca, pronto para usar. Usa o **Demucs** (rede neural da Meta, MIT) se
  estiver instalado; sem ele, um separador simples embutido (qualidade de rascunho).
- **Transpor clips de áudio** (`semitones`, −12 a +12) mantendo o tempo e os formantes: põe um vocal no tom da sua
  música sem a voz ficar "de esquilo".
- **YouTube** (`/yt`): busca e baixa só o áudio de um trecho, via **yt-dlp** instalado por você. O uso do conteúdo
  é responsabilidade de quem usa.
- **Bateria sintetizada** (estilos punchy/909, boomy/808, lofi), com troca de peças por samples seus.
- **Synth subtrativo** com presets: `sub_bass`, `acid_bass`, `reese_bass`, `pluck`, `pad`, `lead`, `keys`, `stab`, `supersaw`.
- **Sampler** cromático a partir de qualquer áudio importado.
- **Mixagem**: ganho, pan, mute/solo, EQ de 3 bandas estilo DJ, filtros, delay sincronizado, reverb, compressor,
  distorção, sidechain "pump" e limitador de segurança no master.
- **Automação**: volume, pan, filtro de DJ bipolar e corte de graves (para transições).
- **Sincronizar músicas** a um BPM **sem mudar a tonalidade** (time-stretch com a biblioteca Signalsmith Stretch, MIT).
  O modo toca-discos (tempo e altura juntos) continua disponível com `"keep_pitch": false`.
- **Copiloto Claude** que propõe opções validadas; se a IA erra uma operação, o app devolve o erro e ela corrige sozinha.
- **Modo offline** (sem chave de API): modelos prontos de bateria, baixo, acordes e transição, para testar o fluxo.
- **Pré-escuta** de uma opção sem aplicar, **desfazer/refazer**, salvar/abrir projeto (`.appdj.json`), **exportar WAV** (24 bits).

## Instalação

Pré-requisitos:
- Rust estável recente (testado com 1.97; o projeto usa edition 2024). Instale em <https://rustup.rs>.
- **Compilador C++ e libclang**: o time-stretch compila uma biblioteca C++ e gera os bindings com `bindgen`.
  - Linux: `sudo apt install build-essential clang libclang-dev libasound2-dev pkg-config`
    (`libasound2-dev` é para o áudio em tempo real).
  - macOS: `xcode-select --install`.
  - Windows: Visual Studio Build Tools (C++) e LLVM (para o libclang).
  Só compilei e testei no Linux. Nos outros sistemas esses requisitos vêm da documentação do `bindgen`/`cc`
  e não foram verificados aqui.

```bash
git clone <este repositório>
cd AppDJ
cargo run --release -p appdj
```

Opcionais (programas externos, procurados no `PATH`):
- **FFmpeg** — abre formatos que o decodificador embutido não abre. Outro caminho: `APPDJ_FFMPEG=/caminho/ffmpeg`.
- **whisper.cpp** (`whisper-cli`) — para `/falar`. Compile conforme o README do whisper.cpp, baixe um modelo
  (ex.: `models/download-ggml-model.sh base`) e defina `APPDJ_WHISPER_MODEL=/caminho/ggml-base.bin`
  (e `APPDJ_WHISPER=/caminho/whisper-cli` se não estiver no `PATH`).

- **Demucs** — separação de elementos de qualidade (`/separar`): `pip install demucs` (precisa de Python e PyTorch;
  baixa o modelo na primeira execução). Outro caminho: `APPDJ_DEMUCS`; outro modelo: `APPDJ_DEMUCS_MODEL`
  (padrão `htdemucs`). Sem GPU, espere minutos por música (não medi aqui).
- **yt-dlp** — para `/yt` (precisa do FFmpeg). Outro caminho: `APPDJ_YTDLP`.

Sem placa de som (servidor/container), compile sem a reprodução e use `/render`:

```bash
cargo run --release -p appdj --no-default-features
```

## Configurando a IA

O copiloto usa a Messages API da Anthropic por HTTP (não existe SDK oficial para Rust). Opções de credencial:

1. **Chave de API**: crie uma no Claude Console e `export ANTHROPIC_API_KEY=...`
2. **Login pelo navegador** com a CLI `ant`: `ant auth login` e depois
   `export ANTHROPIC_AUTH_TOKEN=$(ant auth print-credentials --access-token)` (token de curta duração).

Variáveis opcionais:

| Variável | Padrão | Para quê |
|---|---|---|
| `APPDJ_MODEL` | `claude-opus-5-5` | modelo usado |
| `APPDJ_EFFORT` | `medium` | `low`/`medium`/`high`/`xhigh`/`max`: mais esforço = respostas melhores, mais lentas e caras |
| `ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | proxy/gateway |
| `APPDJ_NO_FALLBACK` | (não definida) | desliga o fallback de servidor |

**Fallback de recusa ligado por padrão**: as requisições enviam `fallbacks: "default"` (beta
`server-side-fallback-2026-07-01`). Se o classificador de segurança recusar um pedido, a própria API refaz no modelo
de fallback recomendado. Para desligar, defina `APPDJ_NO_FALLBACK=1`. Só é enviado para `api.anthropic.com`.

**Custo**: cada pedido envia o prompt de sistema (fica em cache) e um resumo do projeto. Projetos com muitas faixas
ou músicas longas (a curva de energia tem um valor por compasso) geram mais tokens de entrada. Confira os preços
atuais em <https://platform.claude.com/docs/en/about-claude/pricing> — não fixei valores aqui porque mudam.

Sem credencial, o app sobe no **modo offline** automaticamente (ou force com `--offline`).

## Uso

Exemplo **ilustrativo** de sessão (as opções reais dependem do que a IA propuser):

```text
$ cargo run --release -p appdj
AppDJ — produção musical guiada por IA
copiloto: Claude (claude-opus-5-5, effort medium)
áudio: ok (48000 Hz)

> /import ~/Músicas/faixa1.mp3
• faixa1 — faixa1.mp3 — 6:12 · 126 BPM (confiança 97%) · A minor / 8A (confiança 71%; ou a relativa C major)
> /import ~/Músicas/faixa2.flac
> mixa a faixa1 com a faixa2, entrada da segunda no breakdown, troca de graves
… pensando
[1] Troca de graves em 32 — a faixa2 entra sem grave no compasso 97 ...
[2] Corte seco no drop — ...
[3] Filtro longo — ...
> /preview 1          # ouve a opção 1 sem aplicar (começa no primeiro compasso que ela altera)
> /apply 1
> coloca um pad discreto por baixo na transição, na tonalidade das duas
> /preview 2
> /apply 2
> /render mix.wav
> /save meu_set.appdj.json
```

Comandos (`/help` no app):

| Comando | Faz |
|---|---|
| *texto livre* | pede opções ao copiloto |
| `/opts`, `/preview <n> [compasso]`, `/apply <n>`, `/diff <n>`, `/reject` | trabalha com as opções |
| `/new [nome] [bpm]`, `/open <arq>`, `/save [arq]` | projeto |
| `/import <áudio> [as id]`, `/lib` | biblioteca (com análise) |
| `/show` | resumo do projeto (o mesmo texto que a IA recebe) |
| `/bpm <n>`, `/op <json>` | edição manual com a mesma linguagem de operações da IA |
| `/voz <áudio> <bateria\|baixo\|melodia> [compasso N] [faixa ID] [bpm N] [compassos N]` | beatbox/cantarolado → opções com o padrão/as notas |
| `/gravar <bateria\|baixo\|melodia> [N] [contagem N] [metronomo] [opções do /voz]` | grava N compassos (padrão 2) do microfone depois de 1 compasso de clique, no BPM do projeto, e faz o mesmo que o `/voz` |
| `/ref <áudio\|id> [início-fim] [as id]`, `/refs`, `/ref rm <id>` | referências (ex.: `/ref love.mp3 1:23-1:45 as kick`) |
| `/comparar <ref> [de] [até] [faixa ID]` | compara o render com a referência; o resultado vai no próximo pedido à IA |
| `/falar <áudio> [lingua pt\|en\|auto]` | pedido falado → texto (Whisper) → IA |
| `/separar <áudio\|id> [início-fim] [vocal\|instrumental\|bateria\|baixo\|outros\|tudo] [as prefixo] [metodo demucs\|simples]` | separa elementos; cada um vira um sample (`love_vocal`, ...) |
| `/yt buscar <termos>`, `/yt <link\|nº> [início-fim] [as id]` | busca no YouTube e importa o áudio de um trecho (yt-dlp) |
| `/undo`, `/redo` | histórico |
| `/play [compasso]`, `/stop`, `/render <saída.wav> [de] [até]` | áudio |
| `/ai reset` | o copiloto esquece a conversa |

Modo script: `appdj --batch < comandos.txt` (um comando por linha; `#` comenta).

Exemplo do fluxo de "ouvido". Dá para gravar direto no app (`/gravar bateria 2`, use fone para o clique não vazar
no microfone) ou gravar no celular e mandar o arquivo:

```text
> /voz beatbox.m4a bateria compassos 8       # a gravação começa no "1" do compasso
[1] Fiel à gravação ...   [2] Simplificada (colcheias) ...
> /apply 2
> /voz cantarolado.m4a baixo compassos 8
> /ref love_generation.mp3 1:23-1:45 as refkick
> /comparar refkick 1 8 faixa drums
> deixa o kick mais parecido com a referência, numa pegada mais minimal
```

Exemplo de acapella por cima da sua batida:

```text
> /yt buscar love generation bob sinclar
[1] ...
> /yt 1 0:45-1:15 as love               # ou /import arquivo.mp3 as love
> /separar love vocal                     # cria o sample love_vocal (Demucs, se instalado)
> coloca o vocal love_vocal no drop, no tom da minha música, com um reverb curto
```

A IA vê o BPM e o tom detectados do vocal e pode sincronizar (`sync`) e transpor (`semitones`) o clip.

## Como funciona

```
crates/
  appdj-core     modelo do projeto, linguagem de operações (Op), validação, undo, teoria musical
  appdj-engine   decodificação (symphonia + FFmpeg opcional), time-stretch, instrumentos, efeitos, renderizador,
                 análise (BPM/tom), extração de características (features.rs: ataques, timbre, YIN, transcrição), WAV
  appdj-copilot  prompt + resumo do projeto, cliente da Messages API, laço de correção, modo offline
  appdj          app de terminal (REPL), reprodução em tempo real (cpal + ring buffer rtrb)
```

- **Linguagem de operações** (`appdj-core/src/ops.rs`): `add_track`, `add_drum_pattern` (passos tipo
  `"x...x...x...x..."`), `add_chords` (cifras como `Am F C G`, com estilos de acorde e de baixo e condução de vozes
  automática), `add_notes`, `add_audio_clip` (com `from_bar` e sincronização de BPM preservando o tom), `automate`, `add_effect`,
  `set_mixer`, `set_synth`, `clear_range`, etc. Compassos são 1-indexados, como num DAW.
  Cada opção é aplicada de forma **atômica** numa cópia do projeto; só entra se todas as operações forem válidas.
- **Copiloto** (`appdj-copilot/src/claude.rs`): o modelo responde chamando a ferramenta `propose_options`.
  O app valida cada opção; se houver erro, devolve um `tool_result` com `is_error` e o modelo corrige (até 2 vezes).
  O que você fez (aplicou a opção 2, desfez, editou à mão) volta como contexto na rodada seguinte.
- **Áudio**: o mesmo renderizador serve para exportar e para tocar. A reprodução usa uma thread que renderiza
  à frente num ring buffer sem locks; o callback de áudio só copia amostras.
- **Gravação** (`appdj/src/recorder.rs`, `recording.rs`): o clique sai por um stream de saída e o microfone entra
  por outro. As marcas de tempo de streams diferentes do cpal não são comparáveis, então o "1" é localizado pelo
  relógio do sistema mais a latência que cada stream informa; a gravação é cortada de 150 ms antes do "1" até
  400 ms depois do último compasso.
- **Ouvido** (`appdj-engine/src/features.rs`, `appdj-core/src/profile.rs`): ataques por fluxo espectral normalizado
  por banda, com localização fina pelo envelope; timbre de cada ataque medido só na energia nova (o que cresceu mais
  de 6 dB em relação ao trecho anterior, para um hat sobre a cauda de um kick não parecer grave); classificação
  kick/snare/hat por agrupamento do centroide + limites absolutos; YIN para altura. A IA recebe o resultado como
  texto (passos de bateria, notas, perfil numérico) no resumo do projeto.
- **Separação simples** (`appdj-engine/src/separate.rs`): máscaras no espectrograma. Vocal = o que está no centro do
  estéreo (L e R parecidos em módulo e fase), é harmônico (filtro de mediana no tempo) e cai em ~120 Hz–8 kHz;
  bateria = parte percussiva (mediana na frequência); baixo = parte harmônica abaixo de ~180 Hz; instrumental =
  mistura − vocal. O Demucs é chamado como programa externo e os stems que ele grava são importados.
- **Análise**: métodos clássicos de processamento de sinal, sem IA — fluxo espectral + autocorrelação +
  filtro-pente para BPM, refinamento de fase no domínio do tempo, cromagrama por picos tonais + perfis de
  Krumhansl-Kessler para tonalidade.

## Testes

```bash
cargo fmt --all --check
cargo test --workspace
cargo clippy --workspace --all-targets
cargo run -p appdj-engine --example analyze -- arquivo.wav   # diagnóstico da análise
cargo run -p appdj-engine --example pitch_debug -- voz.wav [--pitch]   # ataques/rótulos/altura detectados
```

O CI (GitHub Actions, `.github/workflows/ci.yml`) roda formatação, clippy e testes no Linux, e build e testes no
macOS e no Windows, a cada push.

Os testes incluem um ponta a ponta: renderiza uma música sintética com o próprio engine e verifica que a análise
recupera o BPM (128 e 100), a fase do beat (±12 ms em faixas de cliques) e a tonalidade. Os testes do "ouvido"
usam beatbox e cantarolado **sintéticos** (ruído/senos gerados no teste), inclusive o caso de hats sobre kicks de
cauda longa com baixo sustentado. A separação simples é testada numa mistura sintética (voz no centro, acordes
abertos, bateria e baixo): melhora a relação sinal/distorção (SDR) em ~12 dB no vocal, ~10 dB na bateria e ~9 dB
no baixo. Essa mistura é favorável ao método; em música real o resultado é bem pior.

## Limitações conhecidas (honestas)

- **Sem interface gráfica** ainda: é um REPL de terminal.
- **Reprodução e gravação em tempo real não foram testadas em hardware** neste desenvolvimento (o ambiente de build
  não tinha placa de som). Export para WAV foi testado. A gravação foi exercitada com um dispositivo ALSA virtual
  que lê de um arquivo: o corte caiu no ponto esperado (±10 ms), mas latência de placa real, permissões de microfone
  (macOS/Windows) e formatos de entrada incomuns não foram testados. Se a reprodução falhar, use `/render`; se a
  gravação falhar, grave em outro app e use `/voz`.
- **O copiloto Claude não foi testado contra a API real** neste desenvolvimento (sem acesso de rede à API no
  ambiente de build). O formato das requisições e o tratamento de respostas foram testados com respostas simuladas.
  Faça um teste curto antes de confiar.
- **Time-stretch tem limites**: preserva o tom, mas gera artefatos audíveis em ajustes grandes (o prompt pede à IA
  para preferir músicas com BPM próximo; a taxa é limitada a 0.5–2.0). O áudio é esticado inteiro na primeira vez
  que um clip é tocado ou exportado: numa música de ~2 min isso levou ~2 s no build de desenvolvimento, e o app
  avisa antes. A versão esticada fica em memória (cache) enquanto algum clip usar aquela taxa.
- **Detecção de tonalidade** confunde com frequência a relativa maior/menor (mesmas notas). O app mostra as duas.
  BPM e fase funcionam bem em música com batida marcada; em material sem pulso claro a confiança vem baixa.
- **Fase do compasso** (qual beat é o "1") não é detectada; só a fase do beat. `from_bar` assume que o primeiro
  beat detectado é o início de um compasso.
- Reamostragem por interpolação de Hermite (boa, não de estúdio). Sem plugins VST/AU, sem MIDI externo, sem gravação.
- Só compasso 4/4.
- **O "ouvido" é heurístico e só foi testado com sinais sintéticos**, não com gravações reais de voz. Espere ter de
  ajustar: beatbox real tem sons que não se encaixam em kick/snare/hat; sons mascarados por outros mais altos podem
  sumir (ex.: um hat logo depois de um snare de cauda longa num mix); a gravação precisa começar no "1" e seguir o
  BPM informado. A nota de `/comparar` é uma medida aproximada de semelhança, não de qualidade.
- **`/falar` não teve o reconhecimento testado**: o ambiente de desenvolvimento não conseguia baixar modelos do
  Whisper. Foi verificado que o `whisper-cli` atual aceita as opções e o WAV gerados (com o modelo de teste do
  repositório do whisper.cpp, que não reconhece fala).
- **Separador simples é rascunho**: vaza instrumento no vocal (tudo que é harmônico e está no centro, como teclados e
  pads em mono) e não funciona em áudio mono. Para usar numa música de verdade, instale o Demucs.
- **Demucs e yt-dlp não foram executados de verdade** neste desenvolvimento (os servidores dos modelos do Demucs e o
  YouTube estavam bloqueados no ambiente). As opções de linha de comando foram conferidas no código-fonte atual de
  cada um, e a integração foi testada com programas falsos que imitam a interface e o formato de saída.
- **YouTube**: o yt-dlp quebra de tempos em tempos quando o YouTube muda; atualize-o (`yt-dlp -U` ou pelo gerenciador
  de pacotes). Os termos de uso do YouTube e os direitos autorais das músicas são responsabilidade de quem usa.
- **Transposição** acima de ~±4 semitons soa artificial em voz.

## Próximos passos sugeridos

1. Testar a reprodução em Windows/macOS/Linux reais e o copiloto contra a API real; ajustar o prompt com sessões reais.
2. Interface gráfica (timeline + painel de opções com A/B), provavelmente `egui`.
3. Esticar só o trecho usado de cada clip, em segundo plano, para a primeira reprodução começar na hora.
4. Detecção de downbeat/frases e de seções (intro/drop/breakdown) para a IA posicionar melhor.
5. Exportar MIDI/stems para continuar no FL Studio/Ableton.
6. Streaming das respostas da IA (mostrar o raciocínio/opções chegando).
7. Testar `/separar` com o Demucs e `/voz`/`/gravar` com gravações reais; ajustar limiares do "ouvido".
