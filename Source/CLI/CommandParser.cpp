// ==============================================================================
// #include "CommandParser.h"
// #include "../Engine/AudioEngine.h"
// #include "../Shared/AppState.h"
CommandParser::CommandParser(AudioEngine& engine, AppState& state) : audioEngine(engine), appState(state) {}

juce::String CommandParser::execute(const juce::String& commandLine) {
    // Aqui virá a lógica de parsing
    // Ex: if (commandLine.startsWith("play")) { audioEngine.play(); return "OK"; }
    return "Comando '" + commandLine + "' executado (implementacao pendente).";
}


// ==============================================================================