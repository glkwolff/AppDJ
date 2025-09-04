# AudioDJEditor

O AudioDJEditor é uma aplicação de DJ simples desenvolvida com o framework JUCE. Ele oferece uma interface gráfica e uma interface de linha de comando (CLI) para interagir com o motor de áudio.

## Funcionalidades

*   **Interface Gráfica:** Uma interface simples para visualizar e interagir com as faixas de áudio.
*   **Interface de Linha de Comando:** Controle a aplicação através de comandos de texto.
*   **Motor de Áudio:** Um motor de áudio básico que suporta reprodução, controle de BPM e carregamento de samples.
*   **Kits de Bateria:** Crie e gerencie kits de bateria com seus próprios samples.
*   **Sequenciador:** Adicione notas às faixas para criar sequências.

## Como Começar

Estas instruções irão ajudá-lo a compilar e executar o projeto no seu computador.

### Pré-requisitos

*   **Compilador C++:** Você precisará de um compilador C++ que suporte C++17. Em Windows, o Visual Studio 2022 é recomendado. Em macOS, o Xcode é o padrão.
*   **Framework JUCE:** Este projeto depende do JUCE. Você pode baixá-lo em [juce.com](https://juce.com/get-juce).

### Compilando e Executando o Projeto

1.  **Baixe o JUCE:** Se você ainda não o fez, baixe o framework JUCE e descompacte-o em um local de sua preferência no seu computador.

2.  **Abra o Projucer:** O Projucer é a ferramenta que acompanha o JUCE para gerenciar projetos. Você o encontrará na pasta do JUCE que você baixou. Abra o Projucer.

3.  **Configure o Caminho Global do JUCE:** No Projucer, vá para `File > Global Paths...`. No campo `JUCE Modules`, clique em `...` e selecione a pasta `modules` que está dentro da pasta do JUCE que você baixou. Isso informa ao Projucer onde encontrar os módulos do JUCE.

4.  **Abra o Projeto:** No Projucer, vá para `File > Open...` e selecione o arquivo `AudioDJEditor.jucer` na pasta do projeto.

5.  **Verifique os Módulos:** No painel esquerdo do Projucer, clique na aba `Modules`. Certifique-se de que todos os módulos listados não estão vermelhos. Se estiverem, o caminho global do passo anterior pode não estar correto.

6.  **Salve e Exporte o Projeto:** Vá para `File > Save Project and Open in IDE...`. Isso irá gerar os arquivos de projeto para o seu ambiente de desenvolvimento (IDE), como o Visual Studio ou Xcode, e o abrirá automaticamente.

7.  **Compile e Execute:** Dentro do seu IDE (Visual Studio ou Xcode), você pode agora compilar e executar o projeto. Procure pelo botão "Build" ou "Run" (geralmente um ícone de play). Isso irá compilar o código e iniciar a aplicação AudioDJEditor.

## Interface de Linha de Comando

Os seguintes comandos estão disponíveis no terminal da aplicação:

*   `help`: Mostra a lista de comandos disponíveis.
*   `play`: Inicia a reprodução de áudio.
*   `stop`: Para a reprodução de áudio.
*   `set-bpm <bpm>`: Define o tempo de reprodução em batidas por minuto.
*   `track-new`: Cria uma nova faixa de áudio.
*   `kit-new <nome>`: Cria um novo kit de bateria.
*   `kit-load <nomeDoKit> <nota> <caminho>`: Carrega um sample de áudio para um kit de bateria.
*   `seq-add-note <faixa> <nota> <batida> <duração>`: Adiciona uma nota à sequência de uma faixa.
*   `seq-clear <faixa>`: Limpa a sequência de uma faixa.
