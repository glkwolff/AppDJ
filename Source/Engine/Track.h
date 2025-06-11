// ==============================================================================
#pragma once
#include <JuceHeader.h>

/*
    Track: Representa uma única faixa de áudio no projeto.
    Contém a fonte de áudio (o arquivo) e seu transporte (play/stop).
*/
class Track
{
public:
    Track(juce::AudioFormatManager& formatManager);

    void loadFile(const juce::File& file);
    juce::AudioSource* getAudioSource();

private:
    std::unique_ptr<juce::AudioFormatReaderSource> readerSource;
    std::unique_ptr<juce::TransportAudioSource> transportSource;
};


// ==============================================================================