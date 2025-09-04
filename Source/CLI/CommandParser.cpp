// ==============================================================================
#include "CommandParser.h"
#include "../Engine/AudioEngine.h"
#include "../Shared/AppState.h"
CommandParser::CommandParser(AudioEngine& engine, AppState& state) : audioEngine(engine), appState(state) {}

juce::String CommandParser::execute(const juce::String& commandLine) {
    auto args = juce::StringArray::fromTokens(commandLine, " ", "\"");
    if (args.size() == 0) {
        return "Nenhum comando fornecido.";
    }

    const auto command = args[0].toLowerCase();

    if (command == "help") {
        return "Comandos disponiveis:\n" 
               "  play, stop\n" 
               "  set-bpm <bpm>\n" 
               "  track-new\n" 
               "  kit-new <name>\n" 
               "  kit-load <kitName> <note> <path>\n" 
               "  seq-add-note <track> <note> <beat> <dur>\n" 
               "  seq-clear <track>";
    }
    if (command == "play") {
        audioEngine.play();
        return "Reproducao iniciada.";
    }
    if (command == "stop") {
        audioEngine.stop();
        return "Reproducao parada.";
    }
    if (command == "set-bpm") {
        if (args.size() < 2) return "Uso: set-bpm <bpm>";
        audioEngine.setBpm(args[1].getDoubleValue());
        return "BPM definido para " + args[1];
    }
    if (command == "track-new") {
        audioEngine.createNewTrack();
        return "Nova faixa criada. Total: " + juce::String(appState.getNumTracks());
    }
    if (command == "kit-new") {
        if (args.size() < 2) return "Uso: kit-new <name>";
        appState.addDrumKit(std::make_unique<DrumKit>(args[1]));
        return "Kit '" + args[1] + "' criado.";
    }
    if (command == "kit-load") {
        if (args.size() < 4) return "Uso: kit-load <kitName> <noteNumber> <filePath>";
        
        auto* kit = appState.getDrumKit(args[1]);
        if (kit == nullptr) return "Erro: Kit '" + args[1] + "' nao encontrado.";

        int noteNumber = args[2].getIntValue();
        juce::File file(args[3]);
        if (!file.existsAsFile()) return "Erro: Arquivo nao encontrado em '" + args[3] + "'.";

        audioEngine.loadSampleForKit(args[1], noteNumber, file);

        return "Sample carregado no kit '" + args[1] + "' na nota " + args[2];
    }
    if (command == "seq-add-note") {
        if (args.size() < 5) return "Uso: seq-add-note <trackIndex> <note> <startBeat> <duration>";
        
        int trackIndex = args[1].getIntValue();
        auto* track = appState.getTrack(trackIndex);
        if (track == nullptr) return "Erro: Faixa " + args[1] + " nao encontrada.";

        track->addNote(args[2].getIntValue(), args[3].getDoubleValue(), args[4].getDoubleValue());
        appState.sendChangeMessage(); // Manually trigger UI update
        return "Nota adicionada na faixa " + args[1];
    }
    if (command == "seq-clear") {
        if (args.size() < 2) return "Uso: seq-clear <trackIndex>";
        int trackIndex = args[1].getIntValue();
        auto* track = appState.getTrack(trackIndex);
        if (track == nullptr) return "Erro: Faixa " + args[1] + " nao encontrada.";
        track->clearSequence();
        appState.sendChangeMessage();
        return "Sequencia da faixa " + args[1] + " limpa.";
    }


    return "Comando desconhecido: '" + command + "'. Digite 'help' para ver a lista de comandos.";
}


// ==============================================================================