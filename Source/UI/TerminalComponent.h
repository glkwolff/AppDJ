// ==============================================================================
#pragma once
#include <JuceHeader.h>
#include "../CLI/CommandParser.h"

/*
    TerminalComponent: Um terminal de texto interativo dentro da GUI.
*/
class TerminalComponent  : public juce::Component, public juce::TextEditor::Listener
{
public:
    TerminalComponent(CommandParser& parser);

    void paint(juce::Graphics& g) override;
    void resized() override;
    void textEditorReturnKeyPressed(juce::TextEditor& editor) override;

private:
    CommandParser& commandParser;
    juce::TextEditor outputBox;
    juce::TextEditor inputBox;
};


// ==============================================================================