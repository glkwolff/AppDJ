    }
}

void AudioEngine::loadSampleForKit(const juce::String& kitName, int noteNumber, const juce::File& file)
{
    if (auto* kit = appState.getDrumKit(kitName))
    {
        kit->loadSample(noteNumber, file, formatManager);
    }
}

// ==============================================================================#include "AudioEngine.h"
#include "Track.h"
#include "DrumKit.h"

AudioEngine::AudioEngine(AppState& state) : appState(state)
{
    formatManager.registerBasicFormats();

    // Create a pool of sampler voices
    const int numVoices = 16;
    for (int i = 0; i < numVoices; ++i)
    {
        auto* voice = new juce::AudioTransportSource();
        voices.add(voice);
        mixer.addInputSource(voice, false);
    }

    // The main transport source is just for timing, it doesn't play audio itself
    transport.setSource(nullptr);

    setupAudioDevices();
}

AudioEngine::~AudioEngine()
{
    shutdownAudioDevices();
}

void AudioEngine::setupAudioDevices()
{
    // Use this AudioEngine object as the source for the audio device.
    audioDeviceManager.initialiseWithDefaultDevices(0, 2); // 0 in, 2 out
    audioDeviceManager.addAudioCallback(&audioSourcePlayer);
    audioSourcePlayer.setSource(this);
}

void AudioEngine::shutdownAudioDevices()
{
    audioSourcePlayer.setSource(nullptr);
    audioDeviceManager.removeAudioCallback(&audioSourcePlayer);
}

// --- AudioSource Overrides ---
void AudioEngine::prepareToPlay(int samplesPerBlockExpected, double newSampleRate)
{
    sampleRate = newSampleRate;
    mixer.prepareToPlay(samplesPerBlockExpected, sampleRate);
    transport.prepareToPlay(samplesPerBlockExpected, sampleRate);
}

void AudioEngine::releaseResources()
{
    mixer.releaseResources();
    transport.releaseResources();
}

void AudioEngine::getNextAudioBlock(const juce::AudioSourceChannelInfo& bufferToFill)
{
    // This is the heart of the sequencer.
    transport.getNextAudioBlock(bufferToFill);
    auto transportPosition = transport.getCurrentPosition();
    auto beatsPerSecond = bpm / 60.0;
    auto samplesPerBeat = sampleRate / beatsPerSecond;

    for (int i = 0; i < appState.getNumTracks(); ++i)
    {
        auto* track = appState.getTrack(i);
        if (track == nullptr) continue;

        // For now, let's assume track 0 uses kit 0, etc.
        auto* kit = appState.getDrumKit(i);
        if (kit == nullptr) continue;

        for (const auto& note : track->getSequence())
        {
            auto notePositionInSamples = note.startBeat * samplesPerBeat;

            // Check if the note should be triggered within this buffer
            if (notePositionInSamples >= transportPosition && notePositionInSamples < (transportPosition + bufferToFill.numSamples))
            {
                if (auto* sampleSource = kit->getSourceForNote(note.noteNumber))
                {
                    auto* voice = voices[nextVoice];
                    voice->setSource(sampleSource, 0, nullptr, sampleRate);
                    voice->setPosition(0);
                    voice->start();

                    nextVoice = (nextVoice + 1) % voices.size();
                }
            }
        }
    }

    // Render the output of all voices
    mixer.getNextAudioBlock(bufferToFill);
}


// --- Transport Control ---
void AudioEngine::play()
{
    transport.start();
}

void AudioEngine::stop()
{
    transport.stop();
    transport.setPosition(0);

    // Stop all voices
    for (auto* voice : voices)
    {
        voice->stop();
        voice->setSource(nullptr);
    }
}

void AudioEngine::setBpm(double newBpm)
{
    bpm = newBpm;
}

// --- Old Public Methods ---
void AudioEngine::createNewTrack()
{
    appState.addTrack(std::make_unique<Track>(formatManager));
}

void AudioEngine::loadAudioFileIntoTrack(int trackIndex, const juce::File& file)
{
    // This method is now less relevant for sequencer tracks, but we can keep it for now.
    // It could be used to load longer audio files into a traditional audio track.
    if (auto* track = appState.getTrack(trackIndex))
    {
        track->loadFile(file);
    }
}

// ==============================================================================