// ==============================================================================
// #include "TerminalComponent.h"
TerminalComponent::TerminalComponent(CommandParser& parser) : commandParser(parser) {
    addAndMakeVisible(outputBox);
    outputBox.setMultiLine(true);
    outputBox.setReadOnly(true);

    addAndMakeVisible(inputBox);
    inputBox.setTextToShowWhenEmpty("Digite um comando e pressione Enter...", juce::Colours::grey);
    inputBox.addListener(this);
}

void TerminalComponent::paint(juce::Graphics& g) {
    g.fillAll(juce::Colours::black);
}

void TerminalComponent::resized() {
    auto bounds = getLocalBounds();
    inputBox.setBounds(bounds.removeFromBottom(30));
    outputBox.setBounds(bounds);
}

void TerminalComponent::textEditorReturnKeyPressed(juce::TextEditor& editor) {
    if (&editor == &inputBox) {
        auto command = inputBox.getText();
        auto result = commandParser.execute(command);

        outputBox.moveCaretToEnd();
        outputBox.insertTextAtCaret("> " + command + "\n");
        outputBox.insertTextAtCaret(result + "\n");
        inputBox.clear();
    }
}


// ==============================================================================