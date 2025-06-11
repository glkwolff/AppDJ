// ==============================================================================
// #include "Track.h"
Track::Track(juce::AudioFormatManager& formatManager) {
    // A inicialização principal acontece no método loadFile
}

void Track::loadFile(const juce::File& file) {
    // Implementação para carregar o áudio e configurar o transportSource
}

juce::AudioSource* Track::getAudioSource() {
    return transportSource.get();
}


// ==============================================================================