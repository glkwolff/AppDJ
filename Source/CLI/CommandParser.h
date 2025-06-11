// ==============================================================================
#pragma once
#include <JuceHeader.h>

// Forward declarations
class AudioEngine;
class AppState;

/*
    CommandParser: Analisa e executa comandos de texto.
*/
class CommandParser
{
public:
    CommandParser(AudioEngine& engine, AppState& state);

    juce::String execute(const juce::String& commandLine);

private:
    AudioEngine& audioEngine;
    AppState& appState;
};


// ==============================================================================