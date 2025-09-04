// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "Constants.h"

// Forward declarations
class Track;
class DrumKit;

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

    // --- Drum Kit Methods ---
    void addDrumKit(std::unique_ptr<DrumKit> newKit);
    DrumKit* getDrumKit(const juce::String& kitName);
    DrumKit* getDrumKit(int index);
    int getNumDrumKits() const;

private:
    // A lista de faixas é o coração do nosso estado
    juce::OwnedArray<Track> tracks;
    juce::OwnedArray<DrumKit> kits;
};


// ==============================================================================