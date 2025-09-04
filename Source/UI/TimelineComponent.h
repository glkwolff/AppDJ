// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "../Shared/AppState.h"

/*
    TimelineComponent: O componente visual que desenha as faixas e clipes.
    Ele é um 'ouvinte' do AppState.
*/
class TimelineComponent  : public juce::Component, public juce::ChangeListener
{
public:
    TimelineComponent(AppState& state);
    ~TimelineComponent();

    void paint(juce::Graphics& g) override;
    void resized() override;
    
    // Callback do ChangeListener
    void changeListenerCallback(juce::ChangeBroadcaster* source) override;

    void mouseDown(const juce::MouseEvent& event) override;

private:
    AppState& appState;
};


// ==============================================================================