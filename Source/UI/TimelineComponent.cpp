// ==============================================================================
#include "TimelineComponent.h"

TimelineComponent::TimelineComponent(AppState& state) : appState(state) {
    appState.addChangeListener(this);
}

TimelineComponent::~TimelineComponent() {
    appState.removeChangeListener(this);
}

void TimelineComponent::paint(juce::Graphics& g)
{
    g.fillAll(juce::Colours::darkgrey);

    const float trackHeight = 50.0f;
    const float pixelsPerBeat = 100.0f;
    const int numBeats = 16; // Draw a 16-beat grid for now

    // --- Draw Grid ---
    g.setColour(juce::Colours::dimgrey);
    for (int i = 0; i <= numBeats; ++i)
    {
        float x = i * pixelsPerBeat;
        g.drawVerticalLine(x, 0, getHeight());
    }

    // --- Draw Tracks and Notes ---
    for (int i = 0; i < appState.getNumTracks(); ++i)
    {
        float y = i * trackHeight;
        g.setColour(juce::Colours::lightgrey);
        g.drawRect(0, y, getWidth(), trackHeight, 1.0f);

        auto* track = appState.getTrack(i);
        if (track == nullptr) continue;

        g.setColour(juce::Colours::cornflowerblue);
        for (const auto& note : track->getSequence())
        {
            float noteX = note.startBeat * pixelsPerBeat;
            float noteW = note.duration * pixelsPerBeat;
            g.fillRect(noteX, y + 2.0f, noteW, trackHeight - 4.0f);
        }
    }
}

void TimelineComponent::resized() {}

void TimelineComponent::changeListenerCallback(juce::ChangeBroadcaster* source) {
    if (source == &appState) {
        repaint(); // O estado mudou, redesenhe a timeline
    }
}

void TimelineComponent::mouseDown(const juce::MouseEvent& event)
{
    const float trackHeight = 50.0f;
    const float pixelsPerBeat = 100.0f;

    int trackIndex = event.y / trackHeight;
    double beat = (double)event.x / pixelsPerBeat;

    // Snap to a grid (e.g., 1/4 beats)
    beat = std::round(beat * 4.0) / 4.0;

    if (auto* track = appState.getTrack(trackIndex))
    {
        // For now, hardcode to add MIDI note 60 (C4)
        // A more advanced implementation would let the user choose the note.
        track->addNote(60, beat, 0.2); // duration of 0.2 beats
        appState.sendChangeMessage();
    }
}

// ==============================================================================