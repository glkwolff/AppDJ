// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "Constants.h"

// Forward declarations para evitar includes circulares
class Track;

/*
    AppState: Mantém o estado global da aplicação.
    O Engine escreve neste estado, e a UI lê dele para se atualizar.
    Usa o padrão `ChangeBroadcaster` do JUCE para notificar a UI sobre mudanças.
*/
class AppState : public juce::ChangeBroadcaster
{
public:
    AppState();

    // Funções para manipular o estado (exemplo)
    void addTrack(std::unique_ptr<Track> newTrack);
    Track* getTrack(int index);
    int getNumTracks() const;

private:
    // A lista de faixas é o coração do nosso estado
    juce::OwnedArray<Track> tracks;
};


// ==============================================================================