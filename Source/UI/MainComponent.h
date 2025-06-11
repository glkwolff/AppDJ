// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "TimelineComponent.h"
#include "TerminalComponent.h"
#include "../Engine/AudioEngine.h"
#include "../CLI/CommandParser.h"

/*
    MainComponent: O componente principal da UI que organiza os outros.
*/
class MainComponent   : public juce::Component
{
public:
    MainComponent(AudioEngine& engine, AppState& state, CommandParser& parser);
    void paint(juce::Graphics& g) override;
    void resized() override;

private:
    AudioEngine& audioEngine;
    AppState& appState;
    CommandParser& commandParser;
    
    TimelineComponent timelineComponent;
    TerminalComponent terminalComponent;

    JUCE_DECLARE_NON_COPYABLE_WITH_LEAK_DETECTOR(MainComponent)
};


// ==============================================================================