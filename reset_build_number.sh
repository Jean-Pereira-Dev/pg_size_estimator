#!/bin/bash
# Reset build number to start fresh

echo " Resetting build number..."

if [ -f "build_number.txt" ]; then
    echo "0" > build_number.txt
    echo " Build number reset to 0 (next build will be 1)"
else
    echo "0" > build_number.txt
    echo " Build number file created and set to 0"
fi

echo "Current contents:"
cat build_number.txt