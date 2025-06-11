// ==============================================================================
// #include "TimelineComponent.h"
TimelineComponent::TimelineComponent(AppState& state) : appState(state) {
    appState.addChangeListener(this);
}

TimelineComponent::~TimelineComponent() {
    appState.removeChangeListener(this);
}

void TimelineComponent::paint(juce::Graphics& g) {
    g.fillAll(juce::Colours::darkgrey);
    g.setColour(juce::Colours::white);
    g.drawText("Timeline - Faixas: " + juce::String(appState.getNumTracks()), getLocalBounds(), juce::Justification::centred, 1);
    // Aqui você desenharia as faixas com base no AppState
}

void TimelineComponent::resized() {}

void TimelineComponent::changeListenerCallback(juce::ChangeBroadcaster* source) {
    if (source == &appState) {
        repaint(); // O estado mudou, redesenhe a timeline
    }
}


// ==============================================================================