// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "../Shared/AppState.h"

/*
    AudioEngine: O núcleo de processamento de áudio.
    Gerencia dispositivos, mixagem e o estado do áudio.
*/
class AudioEngine : public juce::AudioSource // Inherit from AudioSource
{
public:
    AudioEngine(AppState& state);
    ~AudioEngine();

    // --- AudioSource Overrides ---
    void prepareToPlay(int samplesPerBlockExpected, double sampleRate) override;
    void getNextAudioBlock(const juce::AudioSourceChannelInfo& bufferToFill) override;
    void releaseResources() override;

    // --- Transport Control ---
    void play();
    void stop();
    void setBpm(double newBpm);

    // --- Old Public Methods (may need refactoring) ---
    void createNewTrack();
        void loadAudioFileIntoTrack(int trackIndex, const juce::File& file);

    // --- Kit/Sample Loading ---
    void loadSampleForKit(const juce::String& kitName, int noteNumber, const juce::File& file);

private:
    void setupAudioDevices();
    void shutdownAudioDevices();

    AppState& appState;

    juce::AudioDeviceManager audioDeviceManager;
    juce::AudioSourcePlayer audioSourcePlayer;
    
    // --- Sequencer Members ---
    juce::MixerAudioSource mixer; // Mixes all our voices
    juce::AudioTransportSource transport; // Main playhead
    double sampleRate = 0.0;
    double bpm = 120.0;

    // A pool of voices to play the drum samples
    juce::OwnedArray<juce::AudioTransportSource> voices;
    int nextVoice = 0;
    
    juce::AudioFormatManager formatManager;
};


// ==============================================================================