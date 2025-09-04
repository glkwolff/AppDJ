// ==============================================================================
#include "DrumKit.h"

DrumKit::DrumKit(const juce::String& kitName) : name(kitName)
{
}

void DrumKit::loadSample(int noteNumber, const juce::File& file, juce::AudioFormatManager& formatManager)
{
    auto* reader = formatManager.createReaderFor(file);
    if (reader != nullptr)
    {
        samples[noteNumber] = std::make_unique<juce::AudioFormatReaderSource>(reader, true);
    }
}

juce::PositionableAudioSource* DrumKit::getSourceForNote(int noteNumber) const
{
    auto it = samples.find(noteNumber);
    if (it != samples.end())
    {
        // Create a new source for playback. This allows the same sample to be triggered
        // multiple times, even if the previous one is still playing.
        return new juce::AudioFormatReaderSource(it->second->getAudioFormatReader(), false);
    }

    return nullptr;
}

const juce::String& DrumKit::getName() const
{
    return name;
}
// ==============================================================================