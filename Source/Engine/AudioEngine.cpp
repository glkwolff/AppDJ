// ==============================================================================
// #include "AudioEngine.h"
AudioEngine::AudioEngine(AppState& state) : appState(state) {
    formatManager.registerBasicFormats();
    setupAudioDevices();
}

AudioEngine::~AudioEngine() {
    shutdownAudioDevices();
}

void AudioEngine::setupAudioDevices() {
    audioDeviceManager.initialiseWithDefaultDevices(0, 2); // 0 in, 2 out
    audioDeviceManager.addAudioCallback(&audioSourcePlayer);
    audioSourcePlayer.setSource(&mixer);
}

void AudioEngine::shutdownAudioDevices() {
    audioSourcePlayer.setSource(nullptr);
    audioDeviceManager.removeAudioCallback(&audioSourcePlayer);
}

void AudioEngine::createNewTrack() {
    // Lógica para criar uma nova faixa e adicioná-la ao mixer e ao AppState
}

void AudioEngine::loadAudioFileIntoTrack(int trackIndex, const juce::File& file) {
    // Lógica para carregar o arquivo no objeto Track correspondente
}

void AudioEngine::play() {
    // Lógica para dar play em todos os transport sources
}

void AudioEngine::stop() {
    // Lógica para parar todos os transport sources
}

// ==============================================================================