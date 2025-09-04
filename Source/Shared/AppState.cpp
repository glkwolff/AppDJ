// ==============================================================================
#include "AppState.h"
#include "../Engine/Track.h"
#include "../Engine/DrumKit.h"

AppState::AppState() {}

// --- Track Methods ---

void AppState::addTrack(std::unique_ptr<Track> newTrack) {
    tracks.add(newTrack.release());
    sendChangeMessage(); // Notifica os 'ouvintes' (a UI) que o estado mudou
}

Track* AppState::getTrack(int index) {
    return tracks[index];
}

int AppState::getNumTracks() const {
    return tracks.size();
}

// --- Drum Kit Methods ---

void AppState::addDrumKit(std::unique_ptr<DrumKit> newKit)
{
    kits.add(newKit.release());
    sendChangeMessage();
}

DrumKit* AppState::getDrumKit(const juce::String& kitName)
{
    for (auto* kit : kits)
    {
        if (kit->getName() == kitName)
        {
            return kit;
        }
    }
    return nullptr;
}

DrumKit* AppState::getDrumKit(int index)
{
    return kits[index];
}

int AppState::getNumDrumKits() const
{
    return kits.size();
}
// ==============================================================================