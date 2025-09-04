// ==============================================================================
#pragma once
#include <JuceHeader.h>

/*
    Track: Representa uma única faixa de áudio no projeto.
    Contém a fonte de áudio (o arquivo) e seu transporte (play/stop).
*/
// ==============================================================================
#pragma once
#include <JuceHeader.h>

// Represents a single event in a sequence
struct Note
{
    int noteNumber;   // MIDI note number, used to map to a drum sample
    double startBeat;
    double duration;
};

/*
    Track: Representa uma única faixa de áudio no projeto.
    Contém a fonte de áudio (o arquivo) e seu transporte (play/stop).
    AGORA: Também contém uma sequência de notas.
*/
class Track
{
public:
    Track(juce::AudioFormatManager& formatManager);

    void loadFile(const juce::File& file);
    juce::AudioSource* getAudioSource();
    juce::TransportAudioSource* getTransportSource();

    // --- Sequencer Methods ---
    void addNote(int noteNumber, double startBeat, double duration);
    void clearSequence();
    const juce::Array<Note>& getSequence() const;

private:
    juce::AudioFormatManager& formatManager;
    std::unique_ptr<juce::AudioFormatReaderSource> readerSource;
    std::unique_ptr<juce::TransportAudioSource> transportSource;

    // --- Sequencer Data ---
    juce::Array<Note> sequence;
};
// ==============================================================================


// ==============================================================================