// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "../Shared/AppState.h"
#include "../Engine/AudioEngine.h"
#include "../CLI/CommandParser.h"
#include "../UI/MainComponent.h"

/*
    App: A classe principal da aplicação JUCE.
    Gerencia o ciclo de vida e instancia as camadas principais.
*/
class App  : public juce::JUCEApplication
{
public:
    App();

    const juce::String getApplicationName() override;
    const juce::String getApplicationVersion() override;
    bool moreThanOneInstanceAllowed() override;

    void initialise(const juce::String& commandLine) override;
    void shutdown() override;

private:
    class MainWindow    : public juce::DocumentWindow
    {
    public:
        MainWindow(juce::String name, juce::Component* component);
        void closeButtonPressed() override;

    private:
        JUCE_DECLARE_NON_COPYABLE_WITH_LEAK_DETECTOR(MainWindow)
    };

    // Ordem de declaração é importante para a inicialização e destruição!
    AppState appState;
    AudioEngine audioEngine;
    CommandParser commandParser;
    std::unique_ptr<MainComponent> mainComponent;
    std::unique_ptr<MainWindow> mainWindow;
};


// ==============================================================================
// === IMPLEMENTAÇÕES (.cpp) ====================================================
// ==============================================================================

// **COLE OS ARQUIVOS .CPP ABAIXO NOS SEUS RESPECTIVOS ARQUIVOS**

// ==============================================================================