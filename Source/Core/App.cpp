// ==============================================================================
// #include "App.h"
App::App() {}
const juce::String App::getApplicationName()     { return "AudioDJEditor"; }
const juce::String App::getApplicationVersion()  { return "0.1.0"; }
bool App::moreThanOneInstanceAllowed()           { return true; }

void App::initialise(const juce::String& commandLine) {
    // Instancia o componente principal da UI e o passa para a janela
    mainComponent = std::make_unique<MainComponent>(audioEngine, appState, commandParser);
    mainWindow.reset(new MainWindow(getApplicationName(), mainComponent.get()));
}

void App::shutdown() {
    mainWindow = nullptr; // Destrói a janela e o componente principal
}

// Implementação da classe da Janela
App::MainWindow::MainWindow(juce::String name, juce::Component* component)
    : DocumentWindow(name, juce::Desktop::getInstance().getDefaultLookAndFeel()
                     .findColour(juce::ResizableWindow::backgroundColourId),
                     DocumentWindow::allButtons)
{
    setUsingNativeTitleBar(true);
    setContentOwned(component, true);
    setResizable(true, true);
    centreWithSize(getWidth(), getHeight());
    setVisible(true);
}

void App::MainWindow::closeButtonPressed() {
    JUCEApplication::getInstance()->systemRequestedQuit();
}


// ==============================================================================