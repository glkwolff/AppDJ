// ==============================================================================
#include "Track.h"

Track::Track(juce::AudioFormatManager& fm) : formatManager(fm) {
    transportSource = std::make_unique<juce::TransportAudioSource>();
}

void Track::loadFile(const juce::File& file) {
    auto* reader = formatManager.createReaderFor(file);

    if (reader != nullptr)
    {
        auto newSource = std::make_unique<juce::AudioFormatReaderSource>(reader, true);
        transportSource->setSource(newSource.get(), 0, nullptr, reader->sampleRate);
        readerSource = std::move(newSource);
    }
}

juce::AudioSource* Track::getAudioSource() {
    return transportSource.get();
}

juce::TransportAudioSource* Track::getTransportSource() {
    return transportSource.get();
}

// --- Sequencer Methods ---

void Track::addNote(int noteNumber, double startBeat, double duration)
{
    sequence.add({ noteNumber, startBeat, duration });
}

void Track::clearSequence()
{
    sequence.clear();
}

const juce::Array<Note>& Track::getSequence() const
{
    return sequence;
}
// ==============================================================================
// ==============================================================================