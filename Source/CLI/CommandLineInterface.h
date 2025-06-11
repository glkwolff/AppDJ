// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "CommandParser.h"

/*
    CommandLineInterface: Gerencia a lógica da interface de linha de comando.
*/
class CommandLineInterface
{
public:
    CommandLineInterface(AudioEngine& engine, AppState& state);
    // Métodos para interagir com a linha de comando, se necessário
    // (Pode ser integrado diretamente no TerminalComponent por simplicidade)

private:
    CommandParser commandParser;
};

// ==============================================================================