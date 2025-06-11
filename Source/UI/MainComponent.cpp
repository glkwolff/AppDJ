// ==============================================================================
// #include "MainComponent.h"
MainComponent::MainComponent(AudioEngine& eng, AppState& sta, CommandParser& par)
    : audioEngine(eng), appState(sta), commandParser(par),
      timelineComponent(sta), terminalComponent(par)
{
    addAndMakeVisible(timelineComponent);
    addAndMakeVisible(terminalComponent);
    setSize(800, 600);
}

void MainComponent::paint(juce::Graphics& g) {
    g.fillAll(getLookAndFeel().findColour(juce::ResizableWindow::backgroundColourId));
}

void MainComponent::resized() {
    auto bounds = getLocalBounds();
    // Divide a tela: 2/3 para a timeline, 1/3 para o terminal
    terminalComponent.setBounds(bounds.removeFromBottom(bounds.getHeight() / 3));
    timelineComponent.setBounds(bounds);
}


// ==============================================================================