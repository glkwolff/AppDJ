// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "../Shared/AppState.h"

/*
    AudioEngine: O núcleo de processamento de áudio.
    Gerencia dispositivos, mixagem e o estado do áudio.
*/
class AudioEngine
{
public:
    AudioEngine(AppState& state);
    ~AudioEngine();

    // Comandos que o CLI ou a UI irão chamar
    void createNewTrack();
    void loadAudioFileIntoTrack(int trackIndex, const juce::File& file);
    void play();
    void stop();

private:
    void setupAudioDevices();
    void shutdownAudioDevices();

    AppState& appState; // Referência ao estado compartilhado

    juce::AudioDeviceManager audioDeviceManager;
    juce::AudioSourcePlayer audioSourcePlayer;
    juce::MixerAudioSource mixer;
    juce::AudioFormatManager formatManager;
};


// ==============================================================================