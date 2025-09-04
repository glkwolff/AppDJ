// ==============================================================================
#pragma once
#include <JuceHeader.h>

/*
    DrumKit: Manages a collection of named audio samples (a drum kit).
*/
class DrumKit
{
public:
    DrumKit(const juce::String& kitName);

    // Loads a sample from a file and maps it to a MIDI note number
    void loadSample(int noteNumber, const juce::File& file, juce::AudioFormatManager& formatManager);

    // Gets a new audio source for a given note number.
    // Returns nullptr if no sample is mapped to this note.
    // The caller is responsible for managing the lifetime of the returned source.
    juce::PositionableAudioSource* getSourceForNote(int noteNumber) const;

    const juce::String& getName() const;

private:
    juce::String name;

    // Maps a MIDI note number to the raw audio data of a sample
    std::map<int, std::unique_ptr<juce::AudioFormatReaderSource>> samples;
};
// ==============================================================================