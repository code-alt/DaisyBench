// Blinks the light on the Daisy, twice and then a pause, so that it cannot be
// mistaken for another program.
#include "daisy_seed.h"

using namespace daisy;

int main()
{
    DaisySeed hw;
    hw.Init();
    while(true)
    {
        for(int i = 0; i < 4; i++)
        {
            hw.SetLed(i % 2 == 0);
            System::Delay(120);
        }
        System::Delay(700);
    }
}
